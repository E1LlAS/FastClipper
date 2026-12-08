//! Лого FastClipper: фиолетовый квадрат с двумя глазами. Всё поведение глаз живёт здесь.
//!
//! Устройство: `react` раз в кадр решает, что лого «чувствует» (режим + эмоция),
//! `animate` доводит взгляд и позу до цели, `paint` рисует. Режим – фоновое поведение
//! (следит, отвёл взгляд, стесняется, дремлет), эмоция – короткая реакция поверх режима.
//!
//! Правило характера: это рабочий инструмент. Вдали от курсора двигаются только глаза,
//! тело дёргается лишь от прямого контакта (наведение, клик) – иначе рябит на краю зрения.
use crate::w::Pal;
use egui::{pos2, vec2, Color32, CornerRadius, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use std::sync::OnceLock;
use std::time::Duration;

// Тайминги поведения, секунды. Собраны здесь, чтобы подстраивать на глаз в одном месте.
const AWAY_MIN: f32 = 2.0; // курсор замер – через столько лого «отворачивается»
const AWAY_RND: f32 = 1.4; // плюс случайная добавка, чтобы не было механично
const DROWSY_AT: f32 = 22.0; // ничего не происходит так долго – веки тяжелеют
const ASLEEP_AT: f32 = 34.0; // и наконец засыпает (после этого кадры не запрашиваются вовсе)
const SHY_AT: f32 = 1.6; // столько курсор лежит на лого – начинает стесняться
const COMBO_GAP: f64 = 0.55; // клики чаще этого считаются серией
const STARTLE_ENTER: f32 = 900.0; // px/с: курсор влетел прямо на лого
const STARTLE_CD: f32 = 4.0; // пугается не чаще этого

// Ход глаз в долях размера лого. При 32 px это 3.2 и 2.7 px: заметно, а до края квадрата
// даже у распахнутого глаза остаётся около 5 px.
const GAZE_X: f32 = 0.10;
const GAZE_Y: f32 = 0.085;

const FRAME: f32 = 0.033; // шаг перерисовки, пока что-то движется
const DEMO_STEP: f64 = 1.5; // FC_LOGO_DEMO: длительность одного показа

#[derive(Clone, Copy, PartialEq, Default)]
enum Emo {
    #[default]
    None,
    Happy,
    Surprised,
    Dizzy,
    Annoyed,
    Startled,
    Caught,
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Mode {
    #[default]
    Idle,
    Watch,
    Away,
    Shy,
    Drowsy,
    Asleep,
}

/// Порядок показа в FC_LOGO_DEMO: шаг k идёт с k*1.5 с по (k+1)*1.5 с, круг 16.5 с.
const DEMO: [(Mode, Emo); 11] = [
    (Mode::Watch, Emo::None),
    (Mode::Away, Emo::None),
    (Mode::Shy, Emo::None),
    (Mode::Drowsy, Emo::None),
    (Mode::Asleep, Emo::None),
    (Mode::Watch, Emo::Happy),
    (Mode::Watch, Emo::Surprised),
    (Mode::Watch, Emo::Dizzy),
    (Mode::Watch, Emo::Annoyed),
    (Mode::Watch, Emo::Caught),
    (Mode::Watch, Emo::Startled),
];

fn demo_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FC_LOGO_DEMO").is_some())
}

/// Форма глаз. Множители от обычного глаза (0.13 x 0.36 размера лого).
#[derive(Clone, Copy)]
struct Pose {
    h: f32,
    w: f32,
    happy: f32,  // 1 – глаз превращён в дужку «∩»
    brow: f32,   // наклон века внутрь-вниз: сердится
    droop: f32,  // веко опущено сверху
    shut: f32,   // глаз закрыт (сон)
    spread: f32, // глаза разведены в стороны
    spin: f32,   // глаза ходят по кругу
}

const NEUTRAL: Pose = Pose { h: 1.0, w: 1.0, happy: 0.0, brow: 0.0, droop: 0.0, shut: 0.0, spread: 0.0, spin: 0.0 };

impl Default for Pose {
    fn default() -> Self {
        NEUTRAL
    }
}

/// Состояние одного экземпляра лого. Лежит во временной памяти egui по id виджета,
/// поэтому лого в сайдбаре и в диалоге живут независимо.
#[derive(Clone, Copy, Default)]
struct State {
    init: bool,
    rng: u32,
    last_now: f64,
    frame: u64,
    wake: f32, // через сколько секунд нужен следующий кадр (бесконечность – не нужен)
    demo_seg: u8,
    // указатель
    prev_ptr: Option<Pos2>,
    anchor: Pos2,
    still_t: f32,
    away_at: f32,
    hover_t: f32,
    was_hov: bool,
    startle_cd: f32,
    // поведение
    mode: Mode,
    emo: Emo,
    emo_t: f32,
    emo_dur: f32,
    combo: u8,
    last_click: f64,
    away_dir: f32,
    away_up: bool,
    peek_in: f32,
    peek_left: f32,
    glance: Vec2,
    glance_in: f32,
    // моргание
    blinking: bool,
    blink_ph: f32,
    blink_in: f32,
    dbl: bool,
    // взгляд: пружина
    gaze: Vec2,
    gaze_v: Vec2,
    // сглаженная поза
    pose: Pose,
    spin_ph: f32,
    press: f32,
    // импульсы тела
    bounce_a: f32,
    bounce_t: f32,
    kick: Vec2,
    kick_t: f32,
    shake_a: f32,
    shake_t: f32,
}

#[derive(Clone, Copy)]
struct Inp {
    ptr: Option<Pos2>,
    hovered: bool,
    down: bool,
    clicked: bool,
    c: Pos2,
    size: f32,
    now: f64,
    seed: u32,
}

impl Inp {
    fn dir(&self) -> Option<Vec2> {
        // курсор ровно в центре: направления нет, normalized() дал бы NaN
        self.ptr.map(|pp| pp - self.c).filter(|v| v.length() > 1.0).map(|v| v.normalized())
    }

    fn near(&self) -> bool {
        self.ptr.is_some_and(|pp| (pp - self.c).length() < self.size * 4.0)
    }
}

/// Лого: глаза следят за курсором, отводят взгляд, моргают и реагируют на клики.
pub fn logo(ui: &mut Ui, p: &Pal, size: f32, now: f64) {
    let (r, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let id = resp.id;
    let frame = ui.ctx().cumulative_frame_nr();
    let mut s = ui.ctx().data_mut(|d| d.get_temp::<State>(id)).unwrap_or_default();
    // Повторный проход того же кадра: только рисуем, иначе клик посчитался бы дважды.
    if !(s.init && s.frame == frame) {
        let v = id.value();
        let inp = Inp {
            ptr: ui.ctx().pointer_latest_pos(),
            hovered: resp.hovered(),
            down: resp.is_pointer_button_down_on(),
            clicked: resp.clicked(),
            c: r.center(),
            size,
            now,
            seed: (v as u32) ^ ((v >> 32) as u32),
        };
        s.think(&inp, frame, demo_on());
    }
    // ui.painter() сам умножает цвета на прозрачность ui, поэтому затухание работает.
    s.paint(ui.painter(), r, size, p.logo);
    let wake = s.wake;
    ui.ctx().data_mut(|d| d.insert_temp(id, s));
    // В покое кадр просим только к ближайшему событию (моргнуть, отвести взгляд), во сне – никогда:
    // движение курсора и так будит egui.
    if wake.is_finite() {
        ui.ctx().request_repaint_after(Duration::from_secs_f32(wake.clamp(FRAME, 3600.0)));
    }
}

impl State {
    /// xorshift32: своя последовательность на экземпляр, без глобального состояния.
    fn rnd(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x >> 8) as f32 / 16_777_216.0
    }

    fn set_emo(&mut self, e: Emo, dur: f32) {
        self.emo = e;
        self.emo_t = 0.0;
        self.emo_dur = dur;
    }

    /// Подпрыгивание: начинается с нуля и вытягивается вверх. Сжатие перед ним даёт нажатие кнопки.
    fn pop(&mut self, a: f32) {
        self.bounce_a = a;
        self.bounce_t = 0.0;
    }

    fn kick(&mut self, v: Vec2) {
        self.kick = v;
        self.kick_t = 0.0;
    }

    fn shake(&mut self, a: f32) {
        self.shake_a = a;
        self.shake_t = 0.0;
    }

    fn think(&mut self, inp: &Inp, frame: u64, demo: bool) {
        // Первый кадр или лого пропустило кадры (диалог закрывали, панель прятали): с чистого листа,
        // иначе доигрывалась бы эмоция из прошлого показа. Считаем по номеру кадра, а не по времени:
        // в покое между кадрами законно проходят секунды.
        if !self.init || frame > self.frame + 1 || inp.now < self.last_now {
            let seed = if self.rng != 0 { self.rng } else { (inp.seed ^ (inp.now * 1000.0) as u32) | 1 };
            *self = State { init: true, rng: seed, last_now: inp.now, ..Default::default() };
            self.blink_in = 1.2 + self.rnd() * 2.5;
            self.glance_in = 1.0 + self.rnd();
            self.away_at = AWAY_MIN + self.rnd() * AWAY_RND;
            self.anchor = inp.ptr.unwrap_or(inp.c);
            self.prev_ptr = inp.ptr;
            self.was_hov = inp.hovered;
            self.mode = if inp.ptr.is_some() { Mode::Watch } else { Mode::Idle };
            self.bounce_t = 10.0;
            self.kick_t = 10.0;
            self.shake_t = 10.0;
        }
        // Время берём из `now`, а не из stable_dt: тот при отложенной перерисовке всегда 1/60,
        // и анимация шла бы вдвое медленнее. el – сколько прошло на самом деле (для таймеров),
        // dt – шаг для пружин: после паузы (покой, свёрнутое окно) это один обычный кадр,
        // иначе первый же кадр нового движения проскакивал бы половину пути.
        let el = ((inp.now - self.last_now) as f32).clamp(0.0, 3600.0);
        let dt = if el > 0.1 { FRAME } else { el };
        self.last_now = inp.now;
        self.frame = frame;

        let mut i = *inp;
        if demo {
            self.script(&mut i, dt);
        } else {
            self.react(&i, el);
        }
        let rest = self.animate(&i, el, dt);
        self.wake = if demo { 0.0 } else { rest };
    }

    /// FC_LOGO_DEMO: настоящий курсор не слушаем, по кругу показываем все состояния из `DEMO`.
    fn script(&mut self, i: &mut Inp, dt: f32) {
        let pos = i.now / DEMO_STEP;
        let seg = pos as usize % DEMO.len();
        let (mode, emo) = DEMO[seg];
        // Watch: виртуальный курсор делает круг за шаг (старт справа, по часовой стрелке).
        // В остальных шагах он стоит справа снизу, как обычно бывает в работе.
        i.ptr = Some(if seg == 0 {
            let a = pos.fract() as f32 * std::f32::consts::TAU;
            i.c + vec2(a.cos(), a.sin()) * (i.size * 4.0)
        } else {
            i.c + vec2(3.0, 2.0) * i.size
        });
        i.hovered = false;
        i.down = false;
        i.clicked = false;
        if self.demo_seg != seg as u8 + 1 {
            self.demo_seg = seg as u8 + 1;
            self.enter(mode, i.dir());
            self.still_t = if mode == Mode::Drowsy { DROWSY_AT + 0.7 * (ASLEEP_AT - DROWSY_AT) } else { 0.0 };
            self.set_emo(emo, DEMO_STEP as f32);
            match emo {
                Emo::Happy => self.pop(0.12),
                Emo::Surprised => self.pop(0.15),
                Emo::Annoyed => self.shake(0.06),
                Emo::Caught => self.kick(vec2(0.0, -0.05)),
                Emo::Startled => {
                    self.kick(i.dir().map_or(vec2(0.0, -0.07), |d| -d * 0.07));
                    self.shake(0.03);
                }
                _ => {}
            }
        }
        self.emo_t += dt;
        // без морганий и подглядываний: кадр в известный момент должен показывать именно это состояние
        self.blinking = false;
        self.blink_in = 9.0;
        self.peek_in = 9.0;
        self.peek_left = 0.0;
        self.away_up = false;
    }

    /// Настоящий ввод: решаем режим и эмоцию.
    fn react(&mut self, i: &Inp, el: f32) {
        // --- указатель: сдвинулся ли и как быстро ---
        let mut moved = false;
        let mut speed = 0.0;
        if let Some(pp) = i.ptr {
            match self.prev_ptr {
                // делитель снизу ограничен: на первом кадре el = 0
                Some(prev) => speed = (pp - prev).length() / el.max(1.0 / 120.0),
                None => moved = true, // вернулся в окно
            }
            // Якорь с порогом 3 px: дрожание мыши на столе не считается движением.
            if (pp - self.anchor).length() > 3.0 {
                moved = true;
            }
            if moved {
                self.anchor = pp;
            }
        }
        let left = self.prev_ptr.is_some() && i.ptr.is_none();
        self.prev_ptr = i.ptr;
        let active = moved || left || i.clicked || i.down;
        let touch = i.hovered || i.clicked || i.down;

        // --- что-то произошло: «поймали» на том, что отвернулся, или разбудили ---
        if active && self.emo == Emo::None {
            match self.mode {
                Mode::Away if moved => {
                    self.set_emo(Emo::Caught, 0.4);
                    // вздрагивает телом, только если курсор рядом; издалека – одними глазами
                    if i.near() {
                        self.kick(vec2(0.0, -0.05));
                    }
                }
                // стряхивает дрёму морганием
                Mode::Drowsy => self.blink_in = 0.0,
                Mode::Asleep => {
                    if touch {
                        self.set_emo(Emo::Startled, 0.6);
                        self.kick(vec2(0.0, -0.07));
                    } else {
                        self.set_emo(Emo::Caught, 0.5);
                    }
                    // сначала распахивает глаза, потом спросонья моргает дважды
                    self.blink_in = 1.0;
                    self.dbl = true;
                }
                _ => {}
            }
        }
        if active {
            self.still_t = 0.0;
            self.away_at = AWAY_MIN + self.rnd() * AWAY_RND;
        } else {
            // курсор стоит или его нет в окне: время покоя идёт в обоих случаях,
            // иначе свёрнутое в фон приложение вечно перерисовывалось бы ради взглядов по сторонам
            self.still_t += el;
        }

        // --- испуг: курсор влетел прямо на лого. Пролёт мимо к кнопкам не считается ---
        self.startle_cd = (self.startle_cd - el).max(0.0);
        if i.hovered && !self.was_hov && speed > STARTLE_ENTER && self.startle_cd <= 0.0 && matches!(self.emo, Emo::None | Emo::Caught) {
            self.set_emo(Emo::Startled, 0.6);
            // отшатывается от курсора
            self.kick(i.dir().map_or(vec2(0.0, -0.07), |d| -d * 0.07));
            self.shake(0.03);
            self.startle_cd = STARTLE_CD;
        }
        self.was_hov = i.hovered;

        // --- клики: серия быстрых кликов наращивает реакцию ---
        if i.clicked {
            self.combo = if i.now - self.last_click < COMBO_GAP { self.combo.saturating_add(1) } else { 1 };
            self.last_click = i.now;
            if self.emo == Emo::Annoyed {
                // уже обижен: любой клик продлевает обиду, лого мотает «нет» и не подпрыгивает
                self.set_emo(Emo::Annoyed, 2.6);
                self.shake(0.06);
            } else {
                self.pop((0.11 + 0.012 * self.combo as f32).min(0.16));
                match self.combo {
                    1..=2 => self.set_emo(Emo::Happy, 0.9),
                    3..=4 => self.set_emo(Emo::Surprised, 0.8),
                    5..=7 => self.set_emo(Emo::Dizzy, 1.6),
                    _ => {
                        self.set_emo(Emo::Annoyed, 2.6);
                        self.shake(0.06);
                    }
                }
            }
        }

        // --- эмоция истекает ---
        if self.emo != Emo::None {
            self.emo_t += el;
            if self.emo_t >= self.emo_dur {
                // после сильных эмоций «смаргивает» – переход читается живее
                if matches!(self.emo, Emo::Dizzy | Emo::Annoyed | Emo::Caught | Emo::Startled) {
                    self.blink_in = self.blink_in.min(0.06);
                }
                if self.emo == Emo::Annoyed {
                    self.combo = 0;
                }
                self.emo = Emo::None;
            }
        }

        // --- фоновый режим. Пороги не дребезжат: still_t и hover_t только растут до сброса ---
        self.hover_t = if i.hovered && !i.down { self.hover_t + el } else { 0.0 };
        let mode = if self.still_t > ASLEEP_AT {
            Mode::Asleep
        } else if self.still_t > DROWSY_AT {
            Mode::Drowsy
        } else if i.ptr.is_none() {
            Mode::Idle
        } else if i.hovered && self.hover_t > SHY_AT {
            Mode::Shy
        } else if self.still_t > self.away_at {
            Mode::Away
        } else {
            Mode::Watch
        };
        if mode != self.mode {
            self.enter(mode, i.dir());
        }
    }

    fn enter(&mut self, mode: Mode, dir: Option<Vec2>) {
        match mode {
            Mode::Away | Mode::Shy => {
                // отворачивается в сторону от курсора; если курсор по центру – куда придётся
                let dx = dir.map_or(0.0, |d| d.x);
                self.away_dir = if dx.abs() > 0.25 {
                    -dx.signum()
                } else if self.rnd() < 0.5 {
                    -1.0
                } else {
                    1.0
                };
                self.away_up = false;
                self.peek_left = 0.0;
                self.peek_in = 2.5 + self.rnd() * 2.5;
                // люди моргают при переводе взгляда
                if mode == Mode::Away && self.rnd() < 0.5 {
                    self.blink_in = self.blink_in.min(0.05);
                }
            }
            Mode::Idle => {
                self.glance = Vec2::ZERO;
                self.glance_in = 0.8 + self.rnd();
            }
            _ => {}
        }
        self.mode = mode;
    }

    /// Украдкой поглядывает на курсор и снова отводит взгляд.
    fn peek(&mut self, el: f32, gap: f32, dur: f32) -> bool {
        if self.peek_left > 0.0 {
            self.peek_left -= el;
            return true;
        }
        self.peek_in -= el;
        if self.peek_in <= 0.0 {
            self.peek_left = dur + self.rnd() * 0.3;
            self.peek_in = gap + self.rnd() * 3.0;
            self.away_up = self.rnd() < 0.35;
        }
        false
    }

    /// Доводит взгляд, моргание и позу до целей. Возвращает, через сколько секунд нужен следующий кадр.
    fn animate(&mut self, i: &Inp, el: f32, dt: f32) -> f32 {
        // --- куда смотреть ---
        // Вблизи взгляд пропорционален расстоянию, вдали упирается в край: глаза не «залипают» в углу.
        let at_ptr = i.ptr.map_or(Vec2::ZERO, |pp| {
            let v = pp - i.c;
            let d = v.length();
            if d < 0.5 { Vec2::ZERO } else { v / d * (d / (d + i.size * 1.1)) }
        });
        let mut tgt = match self.mode {
            Mode::Idle => {
                self.glance_in -= el;
                if self.glance_in <= 0.0 {
                    self.glance = if self.rnd() < 0.4 {
                        Vec2::ZERO
                    } else {
                        vec2(self.rnd() * 1.8 - 0.9, self.rnd() * 0.5 - 0.25)
                    };
                    self.glance_in = 1.5 + self.rnd() * 3.0;
                }
                self.glance
            }
            Mode::Watch => at_ptr,
            Mode::Away => {
                if self.peek(el, 3.0, 0.42) {
                    at_ptr
                } else if self.away_up {
                    // «разглядывает потолок»
                    vec2(self.away_dir * 0.55, -0.8)
                } else {
                    vec2(self.away_dir * 0.95, -0.15)
                }
            }
            Mode::Shy => {
                if self.peek(el, 1.6, 0.3) {
                    at_ptr
                } else {
                    vec2(self.away_dir * 0.7, 0.9)
                }
            }
            Mode::Drowsy => vec2(0.0, 0.5),
            Mode::Asleep => vec2(0.0, 0.7),
        };
        match self.emo {
            Emo::Happy => tgt = at_ptr * 0.25,
            Emo::Surprised | Emo::Startled | Emo::Caught => tgt = at_ptr,
            Emo::Dizzy => tgt = Vec2::ZERO,
            Emo::Annoyed => tgt = at_ptr * 0.6, // сверлит взглядом
            Emo::None => {}
        }

        // Пружина с лёгким перелётом: взгляд «доезжает», а не едет линейно.
        let (k, damp) = match (self.emo, self.mode) {
            (Emo::Caught | Emo::Startled, _) => (420.0, 28.0),
            (Emo::None, Mode::Drowsy | Mode::Asleep) => (30.0, 11.0),
            _ => (190.0, 18.0),
        };
        // 4 подшага: при dt до 0.1 с интегратор остаётся устойчивым
        let hstep = dt / 4.0;
        for _ in 0..4 {
            let a = (tgt - self.gaze) * k - self.gaze_v * damp;
            self.gaze_v += a * hstep;
            self.gaze += self.gaze_v * hstep;
        }

        // --- моргание: неровные интервалы, иногда двойное ---
        let can_blink = self.emo == Emo::None && self.mode != Mode::Asleep || self.emo == Emo::Annoyed;
        let drowsy = self.mode == Mode::Drowsy && self.emo == Emo::None;
        if self.blinking {
            self.blink_ph += dt / if drowsy { 0.45 } else { 0.17 };
            if self.blink_ph >= 1.0 {
                self.blinking = false;
                if self.dbl {
                    self.dbl = false;
                    self.blink_in = 0.08;
                } else {
                    let r = self.rnd();
                    // r*r: чаще короткие паузы, изредка длинные
                    self.blink_in = if drowsy { 1.4 + r * 2.0 } else { 2.0 + r * r * 5.5 };
                    self.dbl = self.rnd() < 0.18;
                }
            }
        } else {
            // во сне таймер стоит: иначе первым делом после пробуждения шло бы моргание
            if self.mode != Mode::Asleep {
                self.blink_in -= el;
            }
            if self.blink_in <= 0.0 && can_blink {
                self.blinking = true;
                self.blink_ph = 0.0;
            }
        }

        // --- поза: цель по режиму и эмоции, дальше сглаживание ---
        // Числа проверены на 32 px, где глаз 4.2 x 11.5 px: изменение меньше ~1.5 px не видно.
        let mut t = NEUTRAL;
        match self.mode {
            // стесняется: глаза поменьше (8.3 px) и вниз. Наклон века на таком размере – каша, его нет
            Mode::Shy => {
                t.h = 0.72;
                t.w = 1.15;
            }
            // веко опускается с 9.2 до 5.2 px
            Mode::Drowsy => t.droop = 0.2 + 0.35 * ((self.still_t - DROWSY_AT) / (ASLEEP_AT - DROWSY_AT)).clamp(0.0, 1.0),
            Mode::Asleep => {
                t.droop = 0.55;
                t.shut = 1.0;
            }
            _ => {}
        }
        match self.emo {
            Emo::Happy => t = Pose { happy: 1.0, spread: 0.04, ..NEUTRAL },
            // распахнутые глаза одной формы, сила разная: 14.4, 14.0 и 13.2 px против 11.5
            Emo::Surprised => t = Pose { h: 1.25, w: 1.3, ..NEUTRAL },
            Emo::Startled => t = Pose { h: 1.22, w: 1.3, ..NEUTRAL },
            Emo::Caught => t = Pose { h: 1.15, w: 1.15, ..NEUTRAL },
            // круглые точки 5.6 x 6.3 px ходят по кругу
            Emo::Dizzy => t = Pose { h: 0.55, w: 1.35, spin: 1.0, ..NEUTRAL },
            // широкий глаз 6.7 x 8 px, веко срезает 4.3 px с внутренней стороны
            Emo::Annoyed => t = Pose { h: 0.7, w: 1.6, brow: 0.9, spread: 0.02, ..NEUTRAL },
            Emo::None => {}
        }
        if i.down {
            t.h *= 0.75; // жмурится под нажатием
        }
        let fast = 1.0 - (-dt * 18.0).exp();
        let slow = 1.0 - (-dt * 3.0).exp();
        let p = &mut self.pose;
        p.h += (t.h - p.h) * fast;
        p.w += (t.w - p.w) * fast;
        p.happy += (t.happy - p.happy) * fast;
        p.brow += (t.brow - p.brow) * fast;
        // веки тяжелеют медленно, а распахиваются сразу
        p.droop += (t.droop - p.droop) * if t.droop > p.droop { slow } else { fast };
        p.shut += (t.shut - p.shut) * if t.shut > p.shut { slow } else { fast };
        p.spread += (t.spread - p.spread) * fast;
        p.spin += (t.spin - p.spin) * (1.0 - (-dt * 8.0).exp());
        let press_to = if i.down { 1.0 } else { 0.0 };
        self.press += (press_to - self.press) * (1.0 - (-dt * 30.0).exp());

        // кружение замедляется к концу головокружения
        let slowdown = if self.emo == Emo::Dizzy { (self.emo_t / self.emo_dur.max(0.01)).min(1.0) } else { 1.0 };
        self.spin_ph = (self.spin_ph + dt * (17.0 - 9.0 * slowdown)) % std::f32::consts::TAU;

        self.bounce_t = (self.bounce_t + dt).min(10.0);
        self.kick_t = (self.kick_t + dt).min(10.0);
        self.shake_t = (self.shake_t + dt).min(10.0);

        // --- когда нужен следующий кадр ---
        const E: f32 = 0.004; // при 32 px это сотые доли пикселя
        let p = &self.pose;
        let moving = self.emo != Emo::None
            || self.blinking
            || (tgt - self.gaze).length() > E
            || self.gaze_v.length() > 0.02
            || (t.h - p.h).abs() > E
            || (t.w - p.w).abs() > E
            || (t.happy - p.happy).abs() > E
            || (t.brow - p.brow).abs() > E
            || (t.droop - p.droop).abs() > 0.02 // в дрёме цель ползёт сама, её догоняем редкими кадрами
            || (t.shut - p.shut).abs() > E
            || (t.spread - p.spread).abs() > E
            || p.spin > E
            || (press_to - self.press).abs() > E
            || self.bounce_t < 1.0
            || self.kick_t < 0.8
            || self.shake_t < 1.2;
        if moving {
            return FRAME;
        }
        // Покой: ждём ближайшее событие. Небольшой запас, чтобы кадр пришёл уже после порога.
        let mut next = f32::INFINITY;
        if can_blink {
            next = next.min(self.blink_in);
        }
        match self.mode {
            Mode::Idle => next = next.min(self.glance_in),
            Mode::Away | Mode::Shy => next = next.min(if self.peek_left > 0.0 { self.peek_left } else { self.peek_in }),
            Mode::Drowsy => next = next.min(0.1),
            _ => {}
        }
        let away = if i.ptr.is_some() { self.away_at } else { f32::INFINITY };
        for th in [away, DROWSY_AT, ASLEEP_AT] {
            if th >= self.still_t {
                next = next.min(th - self.still_t);
            }
        }
        if i.hovered && self.hover_t <= SHY_AT {
            next = next.min(SHY_AT - self.hover_t);
        }
        next + 0.01
    }

    fn paint(&self, pnt: &Painter, r: Rect, size: f32, bg: Color32) {
        let p = &self.pose;
        // --- тело: нажатие приседает (замах), отпускание вытягивает вверх и гасится ---
        // При 32 px: присед 2.2 px, пик прыжка 2.4–3.1 px. До края окна 10 px, обрезки нет.
        let b = self.bounce_a * (-6.5 * self.bounce_t).exp() * (21.0 * self.bounce_t).sin();
        let sy = 1.0 + b - 0.07 * self.press;
        let sx = 1.0 - b * 0.6 + 0.03 * self.press;
        // толчок нарастает за кадр и гаснет: мгновенный скачок выглядел бы как глюк
        let kick = self.kick * ((self.kick_t * 30.0).min(1.0) * (-7.0 * self.kick_t).exp());
        let shake = (self.shake_t * 34.0).sin() * self.shake_a * (-5.0 * self.shake_t).exp();
        let wobble = self.spin_ph.sin() * 0.025 * p.spin;
        // низ остаётся на месте: квадрат «приседает», а не сжимается к центру
        let off = vec2(kick.x + shake + wobble, kick.y + (1.0 - sy) * 0.5) * size;
        let body = Rect::from_center_size(r.center() + off, vec2(size * sx, size * sy));
        pnt.rect_filled(body, CornerRadius::same((size * 0.28) as u8), bg);

        // --- глаза ---
        let ew0 = size * 0.13;
        let eh0 = size * 0.36;
        let open = if self.blinking {
            let ph = self.blink_ph;
            // закрывается быстрее, чем открывается
            if ph < 0.38 { 1.0 - smooth(ph / 0.38) } else { smooth((ph - 0.38) / 0.62) }
        } else {
            1.0
        }
        .min(1.0 - p.shut);
        let ha = p.happy;
        // закрытый глаз – горизонтальная чёрточка 5.8 x 2.3 px, а не точка: так сон и моргание читаются в 32 px
        let w = lerp(ew0 * p.w * (1.0 + 0.4 * (1.0 - open)), size * 0.24, ha);
        let hmin = ew0 * 0.55;
        let h = lerp(lerp(hmin, eh0 * p.h * (1.0 - p.droop), open).max(hmin), size * 0.16, ha);
        // веко опускается сверху: укороченный глаз сдвигаем вниз
        let dy = eh0 * p.h * p.droop * 0.5 * (1.0 - ha) - size * 0.02 * ha;
        for (k, fx) in [0.38_f32, 0.64].into_iter().enumerate() {
            let side = if k == 0 { -1.0 } else { 1.0 };
            // при головокружении глаза ходят по кругу в противофазе, диаметр круга 3.8 px
            let a = self.spin_ph + k as f32 * std::f32::consts::PI;
            let sp = vec2(a.cos(), a.sin()) * (p.spin * 0.06 * size);
            let c = pos2(
                body.center().x + ((fx - 0.5 + side * p.spread) * sx + self.gaze.x * GAZE_X) * size + sp.x,
                body.center().y + self.gaze.y * GAZE_Y * size + dy + sp.y,
            );
            let eye = Rect::from_center_size(c, vec2(w, h));
            pnt.rect_filled(eye, CornerRadius::same((w.min(h) * 0.5).ceil() as u8), Color32::WHITE);
            // радость: вырезаем низ кругом цвета лого – остаётся дужка «∩» толщиной около 2 px
            if ha > 0.05 {
                pnt.circle_filled(pos2(c.x, eye.bottom() - size * 0.03), size * 0.066 * ha, bg);
            }
            // сердится: веко срезает глаз наискось, ниже у переносицы
            if p.brow > 0.03 {
                let depth = p.brow * h * 0.6;
                let (cl, cr) = if side < 0.0 { (0.0, depth) } else { (depth, 0.0) };
                let (xl, xr, top) = (eye.left() - 1.0, eye.right() + 1.0, eye.top());
                pnt.add(Shape::convex_polygon(
                    vec![pos2(xl, top - 1.0), pos2(xr, top - 1.0), pos2(xr, top + cr), pos2(xl, top + cl)],
                    bg,
                    Stroke::NONE,
                ));
            }
        }
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smooth(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}
