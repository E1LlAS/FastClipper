//! Лого FastClipper: фиолетовый квадрат с двумя глазами. Всё поведение глаз живёт здесь.
//!
//! Устройство: `react` раз в кадр решает, что лого «чувствует» (режим + эмоция),
//! `animate` доводит взгляд и позу до цели, `paint` рисует. Режим – фоновое поведение
//! (следит, отвёл взгляд, стесняется, дремлет), эмоция – короткая реакция поверх режима.
//!
//! Правило характера: это рабочий инструмент. Вдали от курсора двигаются только глаза,
//! тело дёргается лишь от прямого контакта (наведение, клик) – иначе рябит на краю зрения.
use crate::w::Pal;
use egui::{pos2, vec2, Color32, CornerRadius, LayerId, Order, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

// Тайминги поведения, секунды. Собраны здесь, чтобы подстраивать на глаз в одном месте.
const AWAY_MIN: f32 = 0.9; // курсор замер – через столько лого «отворачивается»
const AWAY_RND: f32 = 0.5; // плюс случайная добавка, чтобы не было механично
const SAD_AT: f32 = 13.0; // про лого забыли: грустит
const DROWSY_AT: f32 = 26.0; // ничего не происходит так долго – веки тяжелеют
const ASLEEP_AT: f32 = 38.0; // и наконец засыпает (после этого кадры не запрашиваются вовсе)
const SIGH: f32 = 1.6; // длительность вздоха
const SHY_AT: f32 = 1.6; // столько курсор лежит на лого – начинает стесняться
const COMBO_GAP: f64 = 0.55; // клики чаще этого считаются серией
const STARTLE_ENTER: f32 = 900.0; // px/с: курсор влетел прямо на лого
const STARTLE_CD: f32 = 4.0; // пугается не чаще этого

// Ход глаз в долях размера лого. При 32 px это 3.2 и 2.7 px: заметно, а до края квадрата
// даже у распахнутого глаза остаётся около 5 px.
const GAZE_X: f32 = 0.10;
const GAZE_Y: f32 = 0.085;

const FRAME: f32 = 0.033; // шаг перерисовки, пока что-то движется
// Взрыв: если тыкать уже обиженное лого, оно краснеет, раздувается и лопается, а потом возвращается.
const RAGE_MAX: u8 = 5; // столько кликов по обиженному лого – и оно лопается
const RAGE_HOLD: f32 = 1.0; // столько без кликов ярость держится, потом спадает по ступени
const RAGE_STEP: f32 = 0.4; // шаг остывания
const BURST_PRE: f32 = 0.18; // вдох и раскалённая вспышка тела перед хлопком
const BURST_FLY: f32 = 0.72; // трещины и разлёт клочьев
const CRACK: f32 = 0.07; // из них: по раскалённому телу бегут трещины, куски ещё на месте
const BURST_GONE: f32 = 2.4; // на месте лого только пунктирный контур
const BURST_BACK: f32 = 1.25; // возвращается: маленьким, оглядывается, надувается
const BACK_IN: f32 = 0.25; // из них: появляется маленьким
const BACK_PEEK: f32 = 0.85; // до этого момента сидит маленьким и смотрит по сторонам
const BACK_SMALL: f32 = 0.55; // размер «маленького» в долях обычного
// моменты на шкале burst_t
const T_FLY: f32 = BURST_PRE;
const T_GONE: f32 = T_FLY + BURST_FLY;
const T_BACK: f32 = T_GONE + BURST_GONE;
const T_END: f32 = T_BACK + BURST_BACK;
const HOT: Color32 = Color32::from_rgb(0xff, 0x3b, 0x30);
const WHITE_HOT: Color32 = Color32::from_rgb(0xff, 0xf0, 0xdc);
// Самолётик: курсор долго стоит – лого достаёт руки, складывает бумажный самолётик и запускает в курсор.
const PL_OUT: f32 = 0.35; // руки выезжают из-за спины
const PL_FRONT: f32 = 0.6; // сошлись перед лицом, появился лист
const PL_FOLD: f32 = 0.3; // один сгиб; их четыре
const PL_RAISE: f32 = PL_FRONT + 4.0 * PL_FOLD; // рука с самолётиком поднимается
const PL_AIM: f32 = PL_RAISE + 0.4; // прицеливается, щурится
const PL_WIND: f32 = PL_AIM + 0.35; // замах
const T_THROW: f32 = PL_WIND + 0.25; // бросок; дальше полёт pl_dur секунд
const PL_AFTER: f32 = 1.75; // после попадания: смех, выдох, руки прячутся
const PL_MISS: f32 = 1.0; // после промаха: досада, руки прячутся
const LAUGH: f32 = 1.3; // смех: 9–10 толчков на 7.5 Гц, затухают
const PL_GAP: f64 = 180.0; // не чаще раза в три минуты
/// Настройка «Лого может подталкивать курсор самолётиком». Ставит app.rs при загрузке и смене настроек.
pub static NUDGE_ON: AtomicBool = AtomicBool::new(true);
/// Когда самолётик запускали в последний раз (f64 в битах): общий для всех экземпляров лого.
static PLANE_LAST: AtomicU64 = AtomicU64::new(0);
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
    Sorry, // после взрыва: виновато смотрит в пол
    Laugh, // смеётся: глаза дужками, тело мелко трясётся «ха-ха-ха»
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Mode {
    #[default]
    Idle,
    Watch,
    Away,
    Shy,
    Sad, // курсор давно не двигался: одиноко
    Drowsy,
    Asleep,
}

/// Порядок показа в FC_LOGO_DEMO: шаг k идёт с k*1.5 с по (k+1)*1.5 с, круг 19.5 с.
/// Третье поле – «всматривается»: курсор далеко, лого щурится.
const DEMO: [(Mode, Emo, bool); 13] = [
    (Mode::Watch, Emo::None, false),
    (Mode::Watch, Emo::None, true),
    (Mode::Away, Emo::None, false),
    (Mode::Shy, Emo::None, false),
    (Mode::Sad, Emo::None, false),
    (Mode::Drowsy, Emo::None, false),
    (Mode::Asleep, Emo::None, false),
    (Mode::Watch, Emo::Happy, false),
    (Mode::Watch, Emo::Surprised, false),
    (Mode::Watch, Emo::Dizzy, false),
    (Mode::Watch, Emo::Annoyed, false),
    (Mode::Watch, Emo::Caught, false),
    (Mode::Watch, Emo::Startled, false),
];

fn burst_demo() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FC_LOGO_DEMO").is_some_and(|v| v == "burst"))
}

fn plane_demo() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FC_LOGO_DEMO").is_some_and(|v| v == "plane"))
}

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
    brow: f32,   // наклон века внутрь-вниз: сердится; отрицательный – наружу-вниз: грустит
    low: f32,    // глаза опущены на лице, доля размера
    squint: f32, // прищур: веки сверху и снизу срезают пилюлю ровно, углы становятся прямыми
    droop: f32,  // веко опущено сверху
    shut: f32,   // глаз закрыт (сон)
    spread: f32, // глаза разведены в стороны
    spin: f32,   // глаза ходят по кругу
}

const NEUTRAL: Pose = Pose { h: 1.0, w: 1.0, happy: 0.0, brow: 0.0, low: 0.0, squint: 0.0, droop: 0.0, shut: 0.0, spread: 0.0, spin: 0.0 };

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
    // отвёл взгляд – глаза не застывают, а понемногу блуждают около этой точки
    drift: Vec2,
    drift_in: f32,
    drift_ang: f32,
    // всматривается: изредка щурится на далёкий курсор
    peer_in: f32,
    peer_left: f32,
    peer_dur: f32,
    peer_take: bool, // посреди прищура на миг распахивает глаза и щурится снова
    fast_t: f32,     // курсор только что летел быстро
    // вздох в грусти
    sigh_in: f32,
    sigh_t: f32,
    // колпак: кончик с помпоном отстаёт от тела и качается, настроение поднимает или роняет его
    hat_p: Vec2,
    hat_v: Vec2,
    hat_lag: Vec2,
    hat_m: f32,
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
    // ярость и взрыв
    rage: u8,
    rage_cool: f32, // сколько прошло с последнего клика по злому лого
    rage_ph: f32,   // фаза дрожи
    pump_t: f32,    // толчок раздувания от клика
    swell: f32, // сглаженная ярость 0..1: краснеет и раздувается
    burst: bool,
    burst_t: f32,
    // самолётик
    pl: bool,
    pl_t: f32,
    pl_dur: f32,     // время полёта
    pl_from: Pos2,   // откуда вылетает (экранные точки)
    pl_target: Pos2, // куда: курсор в момент начала
    pl_th: f32,      // какой рукой бросает: -1 левой, 1 правой
    pl_hit: bool,    // курсор так и стоял – попал
    pl_rev: bool,    // месть после взрыва: щурится злее
    pl_at: f32,      // сколько секунд покоя ждать
    revenge: f32,    // после взрыва столько секунд ищет случай отомстить
    hands: f32,      // 0 – руки за спиной, 1 – выдвинуты
    laugh_t: f32,    // сколько длится смех
    nudge_n: u8,     // сколько шагов сдвига курсора осталось
    nudge_v: Vec2,   // весь сдвиг в точках egui
    nudge_acc: Vec2, // остаток дробных пикселей
    bseed: u32, // рисунок трещин этого взрыва
    hit: Vec2,  // откуда они расходятся, доли размера от центра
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
    win: Rect,     // окно приложения
    focused: bool, // окно в фокусе
    busy: bool,    // пользователь что-то тянет, печатает или держит кнопку
    ppp: f32,      // физических пикселей в точке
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
            win: ui.ctx().content_rect(),
            focused: ui.ctx().input(|i| i.focused),
            busy: ui.ctx().egui_is_using_pointer()
                || ui.ctx().egui_wants_keyboard_input()
                || ui.ctx().dragged_id().is_some()
                || ui.ctx().memory(|m| m.focused().is_some())
                || ui.ctx().input(|i| i.pointer.any_down()),
            ppp: ui.ctx().pixels_per_point(),
        };
        s.think(&inp, frame, demo_on());
    }
    // ui.painter() сам умножает цвета на прозрачность ui, поэтому затухание работает.
    s.paint(ui.painter(), r, size, p.logo, p.festive);
    if s.pl && s.pl_t >= T_THROW {
        // самолётик летит поверх всего интерфейса; слой только рисует и ввод не перехватывает
        s.paint_flight(&ui.ctx().layer_painter(LayerId::new(Order::Foreground, id.with("plane"))), size);
    }
    // гирлянда мерцает медленно: ей хватает кадра раз в 120 мс; во сне огоньки замирают
    let wake = if p.festive && s.mode != Mode::Asleep { s.wake.min(0.12) } else { s.wake };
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
            self.pump_t = 10.0;
            self.sigh_t = 10.0;
            self.laugh_t = 10.0;
            self.pl_at = 6.0 + 3.0 * self.rnd();
            self.peer_in = 6.0 + 8.0 * self.rnd();
            self.drift_in = 1.0;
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
        if demo && burst_demo() {
            // показ взрыва по шагам: ярость, осколки, пусто, возвращение
            // отрицательное – уровень ярости (-2 = ярость 2), иначе момент burst_t; T_END и больше – уже вернулось
            const T: [f32; 11] = [-2.0, -4.0, 0.15, T_FLY + 0.05, T_FLY + 0.11, T_FLY + 0.25, T_FLY + 0.5, T_GONE + 1.2, T_BACK + 0.42, T_BACK + 0.97, 9.0];
            let k = ((i.now / DEMO_STEP) as usize).min(T.len() - 1);
            self.mode = Mode::Watch;
            if T[k] < 0.0 {
                self.burst = false;
                self.rage = (-T[k]) as u8;
                self.emo = Emo::Annoyed;
                self.emo_dur = 99.0;
            } else if T[k] >= T_END {
                self.burst = false;
                self.rage = 0;
                self.away_dir = -1.0;
                self.emo = Emo::Sorry;
                self.emo_dur = 99.0;
            } else {
                self.burst = true;
                self.burst_t = T[k];
                self.bseed = 7;
                self.hit = vec2(0.12, -0.08);
                self.burst_sync();
            }
            self.blinking = false;
            self.blink_in = 9.0;
            self.peer_in = 9.0;
            i.ptr = None;
        } else if demo && plane_demo() {
            // показ самолётика по шагам. До 10 – время номера; 10+x – доля полёта x; 12+y – y секунд после
            // прилёта; 99 – номер кончился
            const T: [f32; 13] = [0.34, 0.72, 1.02, 1.32, 1.62, 2.4, 2.72, 10.3, 10.7, 12.06, 12.3, 13.1, 99.0];
            let k = ((i.now / DEMO_STEP) as usize).min(T.len() - 1);
            self.mode = Mode::Watch;
            i.ptr = Some(pos2(520.0, 300.0));
            i.hovered = false;
            i.down = false;
            i.clicked = false;
            if T[k] >= 99.0 {
                self.pl = false;
                self.emo = Emo::None;
            } else {
                self.plane_start(&i, false);
                self.pl_t = if T[k] >= 12.0 {
                    T_THROW + self.pl_dur + T[k] - 12.0
                } else if T[k] >= 10.0 {
                    T_THROW + self.pl_dur * (T[k] - 10.0)
                } else {
                    T[k]
                };
                self.plane_sync();
            }
            self.blinking = false;
            self.blink_in = 9.0;
            self.peer_in = 9.0;
        } else if demo {
            self.script(&mut i, dt);
        } else {
            self.react(&i, el);
        }
        let rest = self.animate(&i, el, dt);
        // после взрыва возвращается уже остывшим, своего цвета
        // последняя ступень перед хлопком (RAGE_MAX - 1) уже докрасна
        let want = if self.burst { if self.burst_t < T_GONE { 1.0 } else { 0.0 } } else { (self.rage as f32 / (RAGE_MAX - 1) as f32).min(1.0) };
        // надувается рывком, остывает плавно
        let rate = if want > self.swell { 14.0 } else { 5.0 };
        self.swell += (want - self.swell) * (1.0 - (-dt * rate).exp());
        self.rage_ph = (self.rage_ph + dt * 61.0) % (std::f32::consts::TAU * 10.0);
        self.pump_t = (self.pump_t + dt).min(10.0);
        self.wake = if demo {
            0.0
        } else if self.burst {
            // пока стоит один контур, кадр нужен только к возвращению; всё остальное – каждый кадр
            let t = self.burst_t;
            if t > T_GONE + 0.5 && t < T_BACK { T_BACK - t + 0.005 } else { 0.0 }
        } else if self.swell > 0.01 || self.rage > 0 || self.pl || self.hands > 0.005 || self.nudge_n > 0 {
            0.0
        } else {
            rest
        };
    }

    /// FC_LOGO_DEMO: настоящий курсор не слушаем, по кругу показываем все состояния из `DEMO`.
    fn script(&mut self, i: &mut Inp, dt: f32) {
        let pos = i.now / DEMO_STEP;
        let seg = pos as usize % DEMO.len();
        let (mode, emo, peer) = DEMO[seg];
        // Watch: виртуальный курсор делает круг за шаг (старт справа, по часовой стрелке).
        // В остальных шагах он стоит справа снизу, как обычно бывает в работе.
        i.ptr = Some(if seg == 0 {
            let a = pos.fract() as f32 * std::f32::consts::TAU;
            i.c + vec2(a.cos(), a.sin()) * (i.size * 4.0)
        } else if peer {
            i.c + vec2(9.0, 4.0) * i.size
        } else {
            i.c + vec2(3.0, 2.0) * i.size
        });
        i.hovered = false;
        i.down = false;
        i.clicked = false;
        if self.demo_seg != seg as u8 + 1 {
            self.demo_seg = seg as u8 + 1;
            self.enter(mode, i.dir());
            self.still_t = match mode {
                Mode::Drowsy => DROWSY_AT + 0.7 * (ASLEEP_AT - DROWSY_AT),
                Mode::Sad => SAD_AT + 1.0,
                _ => 0.0,
            };
            self.peer_left = if peer { 9.0 } else { 0.0 };
            self.peer_dur = 9.0;
            self.peer_take = false;
            self.sigh_in = 0.2; // к моменту снимка вздох на середине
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
        self.peer_in = 9.0;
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
        // лопнуло: пока не вернётся, на курсор и клики не отвечает, эмоции ведёт сам взрыв
        if self.burst {
            self.burst_t += el;
            self.still_t = 0.0;
            self.hover_t = 0.0;
            self.was_hov = i.hovered;
            if self.burst_t >= T_END {
                self.burst = false;
                self.rage = 0;
                self.combo = 0;
                self.last_click = i.now - 10.0; // серия кликов начинается заново
                // вернулось и виновато отводит взгляд в пол, потом смаргивает
                let dx = i.dir().map_or(0.0, |d| d.x);
                self.away_dir = if dx < -0.25 { 1.0 } else { -1.0 };
                self.set_emo(Emo::Sorry, 1.4);
                self.revenge = 12.0;
            } else {
                self.burst_sync();
            }
            return;
        }
        // --- курсор доезжает после попадания: маленькими шагами, каждый шаг заново проверяет условия ---
        if self.nudge_n > 0 {
            const W: [f32; 4] = [0.34, 0.28, 0.22, 0.16];
            let n = self.nudge_n as usize;
            let rest = self.nudge_v * W[W.len() - n..].iter().sum::<f32>();
            if self.may_nudge(i, rest) {
                self.nudge_acc += self.nudge_v * W[W.len() - n] * i.ppp;
                let (dx, dy) = (self.nudge_acc.x.round(), self.nudge_acc.y.round());
                self.nudge_acc -= vec2(dx, dy);
                os_nudge(dx as i32, dy as i32);
                self.nudge_n -= 1;
            } else {
                self.nudge_n = 0;
            }
            // сдвиг сделали мы сами: за движение пользователя его не считаем
            self.prev_ptr = None;
            if let Some(pp) = i.ptr {
                self.anchor = pp + rest;
            }
        }
        self.revenge = (self.revenge - el).max(0.0);
        // --- самолётик идёт: на курсор и клики лого отвечает только отменой ---
        if self.pl {
            let before = self.pl_t;
            self.pl_t += el;
            self.hover_t = 0.0;
            self.was_hov = i.hovered;
            let timp = T_THROW + self.pl_dur;
            let stirred = moved || left || i.clicked || i.down || i.ptr.is_none();
            if before < T_THROW && stirred {
                // курсор ушёл до броска: прячет руки и делает вид, что ничего не было
                self.pl = false;
                let dx = i.dir().map_or(0.0, |d| d.x);
                self.away_dir = if dx < -0.25 { 1.0 } else { -1.0 };
                self.set_emo(Emo::Sorry, 0.9);
                self.still_t = 0.0;
                return;
            }
            if before < T_THROW && self.pl_t >= T_THROW {
                // бросок: тело подаётся вслед за рукой
                self.kick((self.pl_target - i.c).normalized() * 0.05);
            }
            if before < timp && stirred {
                self.pl_hit = false; // курсор ушёл, пока самолётик летел: промах
            }
            if before < timp && self.pl_t >= timp && self.pl_hit {
                // первый «ха» – откидывается назад
                self.kick((i.c - self.pl_target).normalized() * 0.04 + vec2(0.0, -0.03));
                let d = (self.pl_target - self.pl_from).normalized() * (8.0 + 7.0 * self.rnd());
                if self.may_nudge(i, d) {
                    self.nudge_n = 4;
                    self.nudge_v = d;
                    self.nudge_acc = Vec2::ZERO;
                }
            }
            if self.pl_hit && before < timp + LAUGH && self.pl_t >= timp + LAUGH {
                self.sigh_t = 0.0; // отсмеялся – довольный выдох
            }
            if self.pl_t >= timp + self.pl_after() {
                self.pl = false;
                self.still_t = 0.0;
                let e = self.emo;
                self.set_emo(e, 0.25);
            } else {
                self.plane_sync();
            }
            return;
        }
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
                // про него вспомнили: грусть сменяется короткой радостью, без испуга
                Mode::Sad => {
                    self.set_emo(Emo::Happy, 0.8);
                    self.pop(0.07);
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
        // курсор пролетел и встал где-то далеко: лого чаще обычного всматривается, что там
        if moved && speed > 700.0 {
            self.fast_t = 0.5;
        } else if !moved && self.fast_t > 0.0 && self.still_t > 0.12 {
            self.fast_t = 0.0;
            let far = i.ptr.is_some_and(|pp| (pp - i.c).length() > i.size * 3.0);
            if far && self.peer_left <= 0.0 && self.rnd() < 0.5 {
                self.peer_in = self.peer_in.min(0.05);
            }
        } else {
            self.fast_t = (self.fast_t - el).max(0.0);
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
                self.rage += 1;
                self.rage_cool = 0.0;
                self.pump_t = 0.0;
                self.shake(0.06 + 0.012 * self.rage as f32);
                if self.rage >= RAGE_MAX {
                    self.burst = true;
                    self.burst_t = 0.0;
                    // трещины пойдут от места последнего тычка; у каждого взрыва свой рисунок
                    self.bseed = (self.rnd() * 16_777_216.0) as u32;
                    let h = i.ptr.map_or(vec2(0.12, -0.08), |pp| (pp - i.c) / i.size);
                    self.hit = vec2(h.x.clamp(-0.2, 0.2), h.y.clamp(-0.2, 0.2));
                    self.burst_sync();
                }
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

        // --- ярость остывает по ступени, если перестали тыкать: цвет и размер плавно уходят назад ---
        if self.rage > 0 {
            self.rage_cool += el;
            if self.rage_cool > RAGE_HOLD {
                self.rage -= 1;
                self.rage_cool -= RAGE_STEP;
            }
        }

        // --- эмоция истекает ---
        if self.emo != Emo::None {
            self.emo_t += el;
            if self.emo_t >= self.emo_dur {
                // после сильных эмоций «смаргивает» – переход читается живее
                if matches!(self.emo, Emo::Dizzy | Emo::Annoyed | Emo::Caught | Emo::Startled | Emo::Sorry) {
                    self.blink_in = self.blink_in.min(0.06);
                }
                if self.emo == Emo::Annoyed {
                    self.combo = 0;
                    self.rage = 0; // остыл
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
        } else if self.still_t > SAD_AT {
            Mode::Sad
        } else if i.ptr.is_none() {
            Mode::Idle
        } else if i.hovered && self.hover_t > SHY_AT {
            Mode::Shy
        } else if self.still_t > self.away_at && self.peer_left <= 0.0 {
            // пока всматривается, не отворачивается
            Mode::Away
        } else {
            Mode::Watch
        };
        if mode != self.mode {
            self.enter(mode, i.dir());
        }
        // --- не пора ли запустить самолётик: курсор давно стоит в окне, в стороне от лого, человек ничем не занят ---
        let ok = i.focused && !i.busy && !i.hovered && i.ptr.is_some_and(|pp| i.win.shrink(8.0).contains(pp) && (pp - i.c).length() > i.size * 1.5);
        if ok && self.emo == Emo::None && self.rage == 0 && self.peer_left <= 0.0 {
            let last = f64::from_bits(PLANE_LAST.load(Ordering::Relaxed));
            let due = self.mode == Mode::Away && self.still_t > self.pl_at && i.now - last > PL_GAP;
            let rev = self.revenge > 0.0 && self.still_t > 1.0;
            if due || rev {
                self.plane_start(i, rev);
                self.pl_t = 0.0;
                self.revenge = 0.0;
                self.pl_at = 6.0 + 3.0 * self.rnd();
                PLANE_LAST.store(i.now.to_bits(), Ordering::Relaxed);
            }
        }
    }

    /// Можно ли сейчас сдвинуть настоящий курсор на `d` точек: настройка включена, окно в фокусе, человек
    /// ничего не тянет, не печатает и не держит кнопку, курсор в окне и после сдвига останется в нём.
    fn may_nudge(&self, i: &Inp, d: Vec2) -> bool {
        NUDGE_ON.load(Ordering::Relaxed) && i.focused && !i.busy && !i.down && i.ptr.is_some_and(|pp| i.win.contains(pp) && i.win.shrink(6.0).contains(pp + d))
    }

    /// Начало номера: запоминаем, куда целиться, какой рукой бросать и сколько самолётику лететь.
    fn plane_start(&mut self, i: &Inp, rev: bool) {
        let target = i.ptr.unwrap_or(i.c + vec2(4.0, 2.0) * i.size);
        let dir = (target - i.c).normalized();
        self.pl = true;
        self.pl_hit = true;
        self.pl_rev = rev;
        self.pl_target = target;
        self.pl_th = if dir.x < 0.0 { -1.0 } else { 1.0 };
        self.pl_from = i.c + (vec2(self.pl_th * 0.64, -0.2) + dir * 0.2 + vec2(0.0, -0.13)) * i.size;
        self.pl_dur = (0.5 + (target - self.pl_from).length() / 1600.0).clamp(0.5, 0.8);
    }

    fn pl_after(&self) -> f32 {
        if self.pl_hit { PL_AFTER } else { PL_MISS }
    }

    /// Смех сам по себе: глаза дужками, тело трясётся. Годится и вне номера с самолётиком.
    #[allow(dead_code)]
    fn laugh(&mut self) {
        self.set_emo(Emo::Laugh, LAUGH);
        self.laugh_t = 0.0;
    }

    /// Толчок смеха 0..1 в этот миг: «ха-ха-ха» на 7.5 Гц с затуханием.
    fn laugh_beat(&self) -> f32 {
        if self.emo == Emo::Laugh && self.laugh_t < LAUGH {
            (std::f32::consts::PI * 7.5 * self.laugh_t).sin().abs() * (-2.0 * self.laugh_t).exp()
        } else {
            0.0
        }
    }

    /// Эмоцию во время номера задаёт его фаза: после попадания смех, после промаха досада.
    fn plane_sync(&mut self) {
        let after = self.pl_t - T_THROW - self.pl_dur;
        let e = if after < 0.0 {
            Emo::None
        } else if !self.pl_hit {
            Emo::Sorry
        } else if after < LAUGH {
            Emo::Laugh
        } else {
            Emo::None
        };
        if self.emo != e {
            self.set_emo(e, 99.0);
        }
        if e == Emo::Laugh {
            self.laugh_t = after;
        }
    }

    /// Где сейчас рука (доли размера от центра тела) и рисовать ли её поверх лица. `s` – сторона: -1 левая.
    fn hand(&self, s: f32) -> (Vec2, bool) {
        let rest = vec2(s * 0.66, 0.05);
        let hidden = vec2(s * 0.36, 0.05);
        let front = vec2(s * 0.29, 0.35); // держит лист за нижние углы
        let t = self.pl_t;
        let (pose, on_top) = if !self.pl || t < PL_OUT {
            (rest, false)
        } else if t < PL_FRONT {
            (rest + (front - rest) * smooth((t - PL_OUT) / (PL_FRONT - PL_OUT)), true)
        } else if t < PL_RAISE {
            // сгибает: на каждом сгибе руки сходятся к середине листа, по очереди то одна, то другая сильнее
            let ph = (t - PL_FRONT) / PL_FOLD;
            let k = ph.fract();
            let tap = if k < 0.45 { (std::f32::consts::PI * k / 0.45).sin() } else { 0.0 };
            let lead = if (ph as i32 % 2 == 0) == (s < 0.0) { 1.0 } else { 0.45 };
            (front + vec2(-s * 0.12, -0.07) * (tap * lead), true)
        } else {
            let timp = T_THROW + self.pl_dur;
            let dir = (self.pl_target - self.pl_from).normalized();
            let up = vec2(s * 0.64, -0.2);
            if t >= timp {
                if self.pl_hit {
                    // смеётся: руки прижаты ко «рту» и подрагивают в такт; отсмеялся – расходятся по бокам
                    let mouth = vec2(s * 0.12, 0.27 - 0.06 * self.laugh_beat());
                    let k = smooth((t - timp) / 0.12) * (1.0 - smooth((t - timp - LAUGH) / 0.2));
                    (rest + (mouth - rest) * k, k > 0.5)
                } else {
                    (rest, false)
                }
            } else if s != self.pl_th {
                (front + (rest - front) * smooth((t - PL_RAISE) / (PL_AIM - PL_RAISE)), t < PL_AIM)
            } else if t < PL_AIM {
                (front + (up - front) * smooth((t - PL_RAISE) / (PL_AIM - PL_RAISE)), true)
            } else if t < PL_WIND {
                (up, false)
            } else if t < T_THROW - 0.05 {
                (up - dir * (0.14 * smooth((t - PL_WIND) / (T_THROW - 0.05 - PL_WIND))), false)
            } else if t < T_THROW {
                (up + dir * (-0.14 + 0.34 * (t - (T_THROW - 0.05)) / 0.05), false)
            } else {
                let back = smooth((t - T_THROW - 0.3) / 0.25);
                (up + dir * 0.2 + (rest - up - dir * 0.2) * back, false)
            }
        };
        (hidden + (pose - hidden) * self.hands.clamp(0.0, 1.0), on_top)
    }

    /// Во время взрыва эмоцию задаёт его фаза: испуг перед хлопком, виноватый вид при возвращении.
    fn burst_sync(&mut self) {
        let t = self.burst_t;
        let e = if t < T_FLY {
            Emo::Startled
        } else if t < T_BACK {
            Emo::None
        } else {
            Emo::Sorry
        };
        if self.emo != e {
            self.set_emo(e, 99.0);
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
            Mode::Sad => {
                self.peek_left = 0.0;
                self.peek_in = 4.0 + self.rnd() * 3.0;
                self.sigh_in = 2.5 + self.rnd() * 2.0;
            }
            _ => {}
        }
        self.drift = Vec2::ZERO;
        self.drift_in = 0.8 + self.rnd() * 0.6;
        self.drift_ang = self.rnd() * std::f32::consts::TAU;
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
        // Отвёл взгляд – и глаза живут дальше: раз в 0.6–1.6 с маленький шаг (8–20% хода) в медленно
        // меняющемся направлении, иногда пауза. Сам поворот «в сторону» остаётся одним движением.
        if self.emo == Emo::None && matches!(self.mode, Mode::Away | Mode::Idle | Mode::Sad) && self.peek_left <= 0.0 {
            self.drift_in -= el;
            if self.drift_in <= 0.0 {
                self.drift_in = 0.6 + self.rnd();
                if self.rnd() > 0.2 {
                    self.drift_ang += (self.rnd() - 0.5) * 1.8;
                    let d = self.drift + vec2(self.drift_ang.cos(), self.drift_ang.sin()) * (0.16 + 0.24 * self.rnd());
                    let l = d.length();
                    if l > 0.5 {
                        // дошёл до края «своей» области: дальше пойдёт обратно
                        self.drift = d * (0.5 / l);
                        self.drift_ang += 2.4;
                    } else {
                        self.drift = d;
                    }
                }
            }
        }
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
                    self.drift = Vec2::ZERO;
                }
                self.glance + self.drift * 0.6
            }
            Mode::Watch => at_ptr,
            Mode::Away => {
                if self.peek(el, 3.0, 0.42) {
                    at_ptr
                } else {
                    // «разглядывает потолок» или смотрит вбок; блуждание не уводит взгляд обратно на курсор
                    let base = if self.away_up { vec2(self.away_dir * 0.55, -0.7) } else { vec2(self.away_dir * 0.8, -0.15) };
                    let mut v = base + self.drift;
                    if v.x * self.away_dir < 0.3 {
                        v.x = 0.3 * self.away_dir;
                    }
                    v
                }
            }
            Mode::Sad => {
                // смотрит в пол; изредка медленно поднимает глаза туда, где был курсор, и снова вниз
                if self.peek(el, 5.0, 1.3) {
                    at_ptr * 0.8
                } else {
                    let v = vec2(0.0, 0.6) + self.drift * 0.8;
                    vec2(v.x, v.y.max(0.25))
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
            Emo::Sorry => tgt = vec2(self.away_dir * 0.6, 0.9),
            Emo::Laugh => tgt = at_ptr * 0.2,
            Emo::None => {}
        }
        if self.pl && self.pl_t < T_THROW + self.pl_dur {
            // складывает – смотрит на руки; целится и провожает самолётик – туда, где стоял курсор
            tgt = if self.pl_t < PL_RAISE {
                vec2(0.0, 0.95)
            } else {
                let v = self.pl_target - i.c;
                let d = v.length();
                if d < 0.5 { Vec2::ZERO } else { v / d * (d / (d + i.size * 1.1)) }
            };
        }
        if self.burst && self.burst_t >= T_BACK {
            // вернулось маленьким: выглядывает влево, вправо, и только потом надувается
            let v = self.burst_t - T_BACK;
            if v < BACK_IN {
                tgt = vec2(0.0, 0.6);
            } else if v < (BACK_IN + BACK_PEEK) * 0.5 {
                tgt = vec2(-0.95, 0.0);
            } else if v < BACK_PEEK {
                tgt = vec2(0.95, 0.0);
            }
        }

        // Пружина с лёгким перелётом: взгляд «доезжает», а не едет линейно.
        let (k, damp) = match (self.emo, self.mode) {
            (Emo::Caught | Emo::Startled, _) => (420.0, 28.0),
            (Emo::None, Mode::Drowsy | Mode::Asleep) => (30.0, 11.0),
            (Emo::None, Mode::Sad) => (70.0, 13.0),
            _ => (190.0, 18.0),
        };
        // 4 подшага: при dt до 0.1 с интегратор остаётся устойчивым
        tgt = vec2(tgt.x.clamp(-1.05, 1.05), tgt.y.clamp(-1.05, 1.05));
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
            // грустит: глаз 5.2 x 9.2 px, опущен на 1.9 px, веко срезает 4.1 px с ВНЕШНЕЙ стороны («домиком»)
            Mode::Sad => t = Pose { h: 0.8, w: 1.25, brow: -0.75, low: 0.06, ..NEUTRAL },
            _ => {}
        }
        // --- всматривается: изредка щурится на далёкий курсор, вблизи глаза обычные ---
        let pdist = i.ptr.map_or(0.0, |pp| (pp - i.c).length() / i.size);
        let can_peer = self.emo == Emo::None && self.mode == Mode::Watch && i.ptr.is_some() && !i.hovered && !i.down && pdist > 1.5;
        if can_peer {
            if self.peer_left > 0.0 {
                self.peer_left -= el;
            } else {
                self.peer_in -= el;
                if self.peer_in <= 0.0 {
                    self.peer_dur = 1.2 + 1.3 * self.rnd();
                    self.peer_left = self.peer_dur;
                    self.peer_in = 6.0 + 8.0 * self.rnd();
                    self.peer_take = self.peer_dur > 1.7 && self.rnd() < 0.4;
                }
            }
            if self.peer_left > 0.0 {
                let e = self.peer_dur - self.peer_left;
                if self.peer_take && e > 0.7 && e < 0.9 {
                    // «показалось?» – на миг распахивает глаза
                    t.h = 1.15;
                    t.w = 1.1;
                } else {
                    // веки сходятся сверху и снизу поровну и срезают пилюлю ровно: глаз становится
                    // прямоугольной щёлкой. При 32 px это 4.8 x 7.8 px вблизи и 7.0 px на далёкий курсор –
                    // не чёрточка и не круглая точка, как у стеснения
                    t.h = 0.68 - 0.07 * ((pdist - 1.5) / 6.0).clamp(0.0, 1.0);
                    t.w = 1.15;
                    t.squint = 1.0;
                }
            }
        } else {
            self.peer_left = 0.0;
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
            // чем злее, тем сильнее таращится и хмурится
            Emo::Annoyed => {
                let rg = (self.rage as f32 / (RAGE_MAX - 1) as f32).min(1.0);
                t = Pose { h: 0.7 + 0.22 * rg, w: 1.6 + 0.15 * rg, brow: 0.9 + 0.1 * rg, spread: 0.02, ..NEUTRAL }
            }
            Emo::Sorry => t = Pose { h: 0.72, w: 1.15, ..NEUTRAL },
            // смеётся: те же дужки, что у радости, чуть шире расставлены
            Emo::Laugh => t = Pose { happy: 1.0, spread: 0.05, ..NEUTRAL },
            Emo::None => {}
        }
        if self.pl && self.emo == Emo::None {
            if self.pl_t >= PL_RAISE + 0.2 && self.pl_t < T_THROW {
                // прицеливается: тот же прищур, что у «всматривается»; мстит – ещё и хмурится
                t = Pose { h: 0.66, w: 1.15, squint: 1.0, brow: if self.pl_rev { 0.5 } else { 0.0 }, ..NEUTRAL };
            } else {
                t = NEUTRAL;
            }
        }
        let hands_to = if self.pl && self.pl_t < T_THROW + self.pl_dur + self.pl_after() - 0.3 { 1.0 } else { 0.0 };
        self.hands += (hands_to - self.hands) * (1.0 - (-dt * 12.0).exp());
        if i.down {
            t.h *= 0.75; // жмурится под нажатием
        }
        let fast = 1.0 - (-dt * 18.0).exp();
        let slow = 1.0 - (-dt * 3.0).exp();
        // грусть находит постепенно, а уходит сразу
        let sad = if self.mode == Mode::Sad && self.emo == Emo::None { slow } else { fast };
        let p = &mut self.pose;
        p.h += (t.h - p.h) * sad;
        p.w += (t.w - p.w) * sad;
        p.happy += (t.happy - p.happy) * fast;
        p.brow += (t.brow - p.brow) * sad;
        p.low += (t.low - p.low) * sad;
        p.squint += (t.squint - p.squint) * fast;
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
        // вздох: в грусти тело раз в 5–9 с медленно оседает и возвращается
        if self.mode == Mode::Sad && self.emo == Emo::None {
            self.sigh_in -= el;
            if self.sigh_in <= 0.0 {
                self.sigh_t = 0.0;
                self.sigh_in = 5.5 + self.rnd() * 3.5;
            }
        }
        self.sigh_t = (self.sigh_t + dt).min(10.0);
        // кончик колпака тянется за верхом тела на мягкой пружине: после прыжка или тряски ещё качается
        let bb = self.bounce_a * (-6.5 * self.bounce_t).exp() * (21.0 * self.bounce_t).sin();
        let kk = self.kick * ((self.kick_t * 30.0).min(1.0) * (-7.0 * self.kick_t).exp());
        self.laugh_t = (self.laugh_t + dt).min(10.0);
        // смех тоже трясёт верх тела: кончик колпака и помпон прыгают в такт
        let top = vec2(kk.x + (self.shake_t * 34.0).sin() * self.shake_a * (-5.0 * self.shake_t).exp(), kk.y - bb - 0.055 * self.laugh_beat());
        for _ in 0..4 {
            let a = (top - self.hat_p) * 140.0 - self.hat_v * 8.0;
            self.hat_v += a * hstep;
            self.hat_p += self.hat_v * hstep;
        }
        self.hat_lag = self.hat_p - top;
        let mood = match (self.emo, self.mode) {
            (Emo::Happy | Emo::Surprised | Emo::Startled, _) => -1.0,
            (Emo::None, Mode::Sad | Mode::Asleep) => 1.0,
            (Emo::None, Mode::Drowsy) => 0.6,
            _ => 0.0,
        };
        self.hat_m += (mood - self.hat_m) * (1.0 - (-dt * 5.0).exp());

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
            || (t.low - p.low).abs() > E
            || (t.squint - p.squint).abs() > E
            || self.peer_left > 0.0
            || self.sigh_t < SIGH + 0.1
            || self.pl
            || self.hands > 0.005
            || self.hat_v.length() > 0.004
            || self.hat_lag.length() > 0.002
            || (mood - self.hat_m).abs() > 0.01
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
            Mode::Idle => next = next.min(self.glance_in).min(self.drift_in),
            Mode::Away | Mode::Shy | Mode::Sad => next = next.min(if self.peek_left > 0.0 { self.peek_left } else { self.peek_in }),
            Mode::Watch if can_peer => next = next.min(self.peer_in),
            Mode::Drowsy => next = next.min(0.1),
            _ => {}
        }
        match self.mode {
            Mode::Away => next = next.min(self.drift_in),
            Mode::Sad => next = next.min(self.drift_in).min(self.sigh_in),
            _ => {}
        }
        let away = if i.ptr.is_some() { self.away_at } else { f32::INFINITY };
        for th in [away, self.pl_at, SAD_AT, DROWSY_AT, ASLEEP_AT] {
            if th >= self.still_t {
                next = next.min(th - self.still_t);
            }
        }
        if i.hovered && self.hover_t <= SHY_AT {
            next = next.min(SHY_AT - self.hover_t);
        }
        next + 0.01
    }

    fn paint(&self, pnt: &Painter, r: Rect, size: f32, bg: Color32, hat: bool) {
        let p = &self.pose;
        // ярость: краснеет и раздувается, как шарик перед тем как лопнуть. Цвет идёт впереди размера:
        // уже на второй ступени тело почти красное
        let (base, size0) = (bg, size);
        let sw = self.swell.clamp(0.0, 1.0);
        let mut bg = mix(bg, HOT, 1.0 - (1.0 - sw) * (1.0 - sw));
        let pump = if self.burst { 0.0 } else { 0.08 * (self.pump_t * 40.0).min(1.0) * (-9.0 * self.pump_t).exp() };
        let mut size = size * (1.0 + 0.18 * sw + pump);
        // мелкая дрожь от злости: при 30 кадрах/с фаза скачет, получается неровно, как надо
        let mut tremble = vec2(self.rage_ph.sin(), (self.rage_ph * 1.7).cos() * 0.6) * (0.026 * sw * sw);
        let mut yoff = 0.0;
        if self.burst {
            let t = self.burst_t;
            if t < T_FLY {
                // вдох: тело поджимается, потом рывком раздувается и раскаляется добела
                let u = t / BURST_PRE;
                let sc = if u < 0.45 {
                    1.0 - 0.10 * smooth(u / 0.45)
                } else {
                    let q = (u - 0.45) / 0.55;
                    0.90 + 0.34 * q * q
                };
                size *= sc;
                bg = mix(bg, WHITE_HOT, 0.8 * u * u);
                tremble *= 1.6;
            } else if t < T_GONE {
                self.paint_shards(pnt, r.center(), size * 1.2, bg, hat);
                return;
            } else {
                // пусто, но видно, что место занято: бледный пунктирный контур лого
                let a = 0.42 * smooth((t - T_GONE) / 0.45) * (1.0 - smooth((t - T_BACK - BACK_PEEK) / 0.25));
                if a > 0.01 {
                    let half = size0 * 0.46;
                    let rr = size0 * 0.24;
                    let mut path = Vec::with_capacity(26);
                    for (j, (sx, sy)) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].into_iter().enumerate() {
                        let ac = r.center() + vec2(sx * (half - rr), sy * (half - rr));
                        for n in 0..=5 {
                            let ang = std::f32::consts::PI + std::f32::consts::FRAC_PI_2 * (j as f32 + n as f32 / 5.0);
                            path.push(ac + vec2(ang.cos(), ang.sin()) * rr);
                        }
                    }
                    path.push(path[0]);
                    let st = Stroke::new((size0 * 0.035).max(1.0), base.gamma_multiply(a));
                    pnt.extend(Shape::dashed_line(&path, st, size0 * 0.11, size0 * 0.09));
                }
                if t < T_BACK {
                    return;
                }
                // возвращается: сперва маленьким у нижнего края контура, оглядывается, потом надувается с перелётом
                let v = t - T_BACK;
                let back = |u: f32| {
                    let (c1, u) = (1.70158, u.clamp(0.0, 1.0) - 1.0);
                    1.0 + (c1 + 1.0) * u * u * u + c1 * u * u
                };
                let sc = if v < BACK_PEEK { BACK_SMALL * back(v / BACK_IN) } else { BACK_SMALL + (1.0 - BACK_SMALL) * back((v - BACK_PEEK) / (BURST_BACK - BACK_PEEK)) };
                let sc = sc.max(0.05);
                size *= sc;
                yoff = (1.0 - sc.min(1.0)) * size0 * 0.3;
            }
        }
        // --- тело: нажатие приседает (замах), отпускание вытягивает вверх и гасится ---
        // При 32 px: присед 2.2 px, пик прыжка 2.4–3.1 px. До края окна 10 px, обрезки нет.
        let b = self.bounce_a * (-6.5 * self.bounce_t).exp() * (21.0 * self.bounce_t).sin();
        // вздох: верх оседает на 1.5 px при 32 px и возвращается
        let sigh = if self.sigh_t < SIGH { (std::f32::consts::PI * (self.sigh_t / SIGH).powf(0.7)).sin().powi(2) } else { 0.0 };
        // смех: тело мелко подпрыгивает и чуть вытягивается на каждом «ха» (2 px при 38 px)
        let lb = self.laugh_beat();
        let sy = 1.0 + b - 0.07 * self.press - 0.05 * sigh + 0.04 * lb;
        let sx = 1.0 - b * 0.6 + 0.03 * self.press + 0.015 * sigh;
        // толчок нарастает за кадр и гаснет: мгновенный скачок выглядел бы как глюк
        let kick = self.kick * ((self.kick_t * 30.0).min(1.0) * (-7.0 * self.kick_t).exp());
        let shake = (self.shake_t * 34.0).sin() * self.shake_a * (-5.0 * self.shake_t).exp();
        let wobble = self.spin_ph.sin() * 0.025 * p.spin;
        // низ остаётся на месте: квадрат «приседает», а не сжимается к центру
        let off = (vec2(kick.x + shake + wobble, kick.y + (1.0 - sy) * 0.5 - 0.035 * lb) + tremble) * size + vec2(0.0, yoff);
        let body = Rect::from_center_size(r.center() + off, vec2(size * sx, size * sy));
        // руки: пока сбоку – рисуются до тела и выезжают из-под его края; перед лицом – после глаз
        let show_hands = self.hands > 0.01 && !self.burst;
        if show_hands {
            for s in [-1.0_f32, 1.0] {
                let (hp, on_top) = self.hand(s);
                if !on_top {
                    paint_hand(pnt, body.center() + hp * size, size, bg, hp.x.abs(), false);
                }
            }
        }
        pnt.rect_filled(body, CornerRadius::same((size * 0.28) as u8), bg);
        if hat {
            // новогодняя тема: гирлянда обвивает тело, сверху колпак, всё двигается вместе с лого
            paint_garland(pnt, body, size, self.last_now, sw);
            // грустит или спит – кончик поникает, радуется – задирается
            let tip = self.hat_lag * 1.3 + if self.hat_m > 0.0 { vec2(0.03, 0.05) } else { vec2(-0.03, 0.09) } * self.hat_m;
            // от злости колпак растягивается вширь вместе с телом, но выше не становится: над лого всего 10 px
            paint_hat(pnt, pos2(body.center().x, body.top()), body.width(), size.min(size0), 0.0, 1.0, tip);
        }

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
        .min(1.0 - p.shut)
            * (1.0 - 0.25 * sigh); // на вздохе веки чуть прикрываются
        let ha = p.happy;
        // закрытый глаз – горизонтальная чёрточка 5.8 x 2.3 px, а не точка: так сон и моргание читаются в 32 px
        let w = lerp(ew0 * p.w * (1.0 + 0.4 * (1.0 - open)), size * 0.24, ha);
        let hmin = ew0 * 0.55;
        let h = lerp(lerp(hmin, eh0 * p.h * (1.0 - p.droop), open).max(hmin), size * 0.16, ha);
        // веко опускается сверху: укороченный глаз сдвигаем вниз
        let dy = eh0 * p.h * p.droop * 0.5 * (1.0 - ha) - size * 0.02 * ha;
        // новогодний красный нос оленя: между глазами и чуть ниже, за взглядом идёт слабее глаз
        let nose = pos2(body.center().x + (0.01 * sx + self.gaze.x * GAZE_X * 0.6) * size, body.center().y + (0.2 * sy + self.gaze.y * GAZE_Y * 0.6) * size);
        if hat {
            pnt.circle_filled(nose, size * 0.14, NOSE.gamma_multiply(0.30));
        }
        for (k, fx) in [0.38_f32, 0.64].into_iter().enumerate() {
            let side = if k == 0 { -1.0 } else { 1.0 };
            // при головокружении глаза ходят по кругу в противофазе, диаметр круга 3.8 px
            let a = self.spin_ph + k as f32 * std::f32::consts::PI;
            let sp = vec2(a.cos(), a.sin()) * (p.spin * 0.06 * size);
            let c = pos2(
                body.center().x + ((fx - 0.5 + side * p.spread) * sx + self.gaze.x * GAZE_X) * size + sp.x,
                body.center().y + (self.gaze.y * GAZE_Y + p.low) * size + dy + sp.y,
            );
            let eye = Rect::from_center_size(c, vec2(w, h));
            pnt.rect_filled(eye, CornerRadius::same(lerp(w.min(h) * 0.5, 0.8, p.squint).ceil() as u8), Color32::WHITE);
            // радость: вырезаем низ кругом цвета лого – остаётся дужка «∩» толщиной около 2 px
            if ha > 0.05 {
                pnt.circle_filled(pos2(c.x, eye.bottom() - size * 0.03), size * 0.066 * ha, bg);
            }
            // сердится: веко срезает глаз наискось, ниже у переносицы
            // грустит: то же веко, но ниже у внешнего края
            if p.brow.abs() > 0.03 {
                let depth = p.brow.abs() * h * 0.6;
                let (cl, cr) = if (side < 0.0) == (p.brow > 0.0) { (0.0, depth) } else { (depth, 0.0) };
                let (xl, xr, top) = (eye.left() - 1.0, eye.right() + 1.0, eye.top());
                pnt.add(Shape::convex_polygon(
                    vec![pos2(xl, top - 1.0), pos2(xr, top - 1.0), pos2(xr, top + cr), pos2(xl, top + cl)],
                    bg,
                    Stroke::NONE,
                ));
            }
        }
        if hat {
            // на покрасневшем теле нос темнеет, иначе слился бы с ним
            let rn = vec2(sx, sy) * (size * 0.07);
            pnt.add(Shape::ellipse_filled(nose, rn * 1.25, Color32::from_rgb(0x7a, 0x0a, 0x14).gamma_multiply(0.55)));
            pnt.add(Shape::ellipse_filled(nose, rn, mix(NOSE, Color32::from_rgb(0x9a, 0x0c, 0x16), sw * 0.8)));
            pnt.circle_filled(nose + vec2(-0.024, -0.026) * size, (size * 0.022).max(0.7), Color32::WHITE.gamma_multiply(0.9));
        }
        if show_hands {
            let t = self.pl_t;
            // лист и самолётик в руках: до броска
            if self.pl && t >= PL_FRONT - 0.08 && t < T_THROW {
                if t < PL_RAISE {
                    let ph = ((t - PL_FRONT) / PL_FOLD).max(0.0);
                    let k = ph.fract();
                    // в момент сгиба лист на миг сплющивается
                    let sq = if t >= PL_FRONT && k < 0.3 { 1.0 - 0.45 * (std::f32::consts::PI * k / 0.3).sin() } else { 1.0 };
                    paint_paper(pnt, body.center() + vec2(0.0, 0.27) * size, size, (ph as usize).min(3), sq);
                } else {
                    let dir = (self.pl_target - self.pl_from).normalized();
                    let (hp, _) = self.hand(self.pl_th);
                    let lift = smooth((t - PL_RAISE) / (PL_AIM - PL_RAISE));
                    let c = body.center() + (hp + vec2(0.0, -0.13 * lift)) * size;
                    paint_plane(pnt, c, (size * 0.46).max(14.0), dir.y.atan2(dir.x) * lift, 1.0, 1.0);
                }
            }
            for s in [-1.0_f32, 1.0] {
                let (hp, on_top) = self.hand(s);
                if on_top {
                    paint_hand(pnt, body.center() + hp * size, size, bg, hp.x.abs(), true);
                }
            }
        }
    }

    /// Самолётик в полёте и его приземление: рисуется на слое поверх интерфейса, в экранных точках.
    fn paint_flight(&self, pnt: &Painter, size: f32) {
        let t = self.pl_t - T_THROW;
        let (a, b) = (self.pl_from, self.pl_target);
        let v = b - a;
        let dist = v.length().max(1.0);
        let dir = v / dist;
        // лёгкая дуга вверх: бумага планирует
        let ctrl = a + v * 0.5 + vec2(0.0, -(dist * 0.18).min(60.0));
        let at = |e: f32| {
            let m = 1.0 - e;
            (a.to_vec2() * (m * m) + ctrl.to_vec2() * (2.0 * m * e) + b.to_vec2() * (e * e)).to_pos2()
        };
        let len = (size * 0.46).max(16.0);
        if t < self.pl_dur {
            // со старта быстро, к цели чуть замедляется
            let e = 1.0 - (1.0 - t / self.pl_dur).powf(1.5);
            let pos = at(e);
            let tan = at((e + 0.02).min(1.0)) - at((e - 0.02).max(0.0));
            // бледный след
            for n in 1..=7 {
                let (e0, e1) = ((e - 0.03 * n as f32).max(0.0), (e - 0.03 * (n - 1) as f32).max(0.0));
                pnt.line_segment([at(e0), at(e1)], Stroke::new(1.4, Color32::WHITE.gamma_multiply(0.38 * (1.0 - n as f32 / 8.0))));
            }
            // нос самолётика, а не его середина, приходит в цель
            let ang = tan.y.atan2(tan.x) + (t * 21.0).sin() * 0.06;
            paint_plane(pnt, pos - vec2(ang.cos(), ang.sin()) * (len * 0.5), len, ang, 1.0, 1.0);
        } else {
            let tt = t - self.pl_dur;
            let u = (tt / 0.45).clamp(0.0, 1.0);
            // хлопок: короткие лучики от места удара
            if self.pl_hit && tt < 0.25 {
                let q = tt / 0.25;
                let st = Stroke::new(1.3, Color32::WHITE.gamma_multiply(0.8 * (1.0 - q)));
                for n in 0..6 {
                    let d = vec2((n as f32 * 1.05 + 0.4).cos(), (n as f32 * 1.05 + 0.4).sin());
                    pnt.line_segment([b + d * (3.0 + 6.0 * q), b + d * (5.0 + 11.0 * q)], st);
                }
            }
            if u < 1.0 {
                // самолётик сминается, отскакивает назад и падает
                let pos = b - dir * (len * 0.5 + 16.0 * u) + vec2(0.0, 46.0 * u * u);
                paint_plane(pnt, pos, len * (1.0 - 0.25 * u), dir.y.atan2(dir.x) + 5.0 * u * u, 1.0 - u * u, 1.0 - 0.45 * smooth(u * 3.0));
            }
        }
    }
}


impl State {
    /// Хлопок, а не нарезка: от места тычка к контуру расходятся шесть ломаных трещин, тело рвётся на
    /// неровные клинья (внешние держат скруглённый контур лого) и мелкие треугольные клочки у центра.
    /// Сначала по раскалённому телу бегут тёмные трещины, потом клочья резко отлетают и тут же тормозят,
    /// сжимаются, как лопнувшая резина, крутятся каждый по-своему; мелочь порхает вниз дольше.
    /// Лого стоит в левом верхнем углу окна, поэтому вправо и вниз энергии больше.
    fn paint_shards(&self, pnt: &Painter, c0: Pos2, s0: f32, bg: Color32, hat: bool) {
        use std::f32::consts::FRAC_PI_2;
        let t0 = self.burst_t - T_FLY;
        let tt = (t0 - CRACK).max(0.0); // время полёта
        let u = (tt / (BURST_FLY - CRACK)).clamp(0.0, 1.0);
        let tau = (1.0 - (-3.2 * tt).exp()) / 3.2; // путь при единичной скорости с торможением
        let snap = (1.0 - (-7.0 * tt).exp()) / 7.0; // то же для резины: рывок и резкая остановка
        let shrink = 1.0 - (-tt / 0.08).exp(); // натяжение пропало – клочок сразу съёживается
        let fade = 1.0 - smooth((u - 0.45) / 0.55);
        let spin = (tau * 3.2).powi(2) * 1.3;
        let grav = vec2(0.0, s0 * 1.5 * tt * tt);
        let hot = mix(bg, WHITE_HOT, 0.8 * (-tt / 0.07).exp());
        let place = |pts: &mut Vec<Pos2>, pivot: Vec2, sc: f32, ang: f32, c: Pos2| {
            let (sn, cs) = ang.sin_cos();
            for q in pts.iter_mut() {
                let d = (q.to_vec2() - pivot) * sc;
                *q = pos2(c.x + d.x * cs - d.y * sn, c.y + d.x * sn + d.y * cs);
            }
        };
        let fr = fracture(c0, s0, self.hit * s0, self.bseed);
        let n = fr.outer.len();
        for (k, poly) in fr.outer.iter().chain(fr.inner.iter()).enumerate() {
            let small = k >= n;
            let (v1, v2, v3) = (h01(self.bseed, 40 + k as u32), h01(self.bseed, 60 + k as u32), h01(self.bseed, 80 + k as u32));
            let cen = poly.iter().fold(Vec2::ZERO, |a, q| a + q.to_vec2()) / poly.len() as f32;
            let dir = (cen - fr.p.to_vec2()).normalized();
            let bias = 1.0 + 0.5 * (0.65 * dir.x + 0.35 * dir.y);
            // мелочь летит недалеко, зато порхает: медленнее падает и качается из стороны в сторону
            let (speed, fall, sway) = if small { (1.6 + 1.6 * v1, 0.45, 0.07) } else { (2.6 + 1.8 * v1, 0.75 + 0.3 * v2, 0.02) };
            let c = cen.to_pos2() + dir * (s0 * speed * bias * snap) + grav * fall + vec2((tt * (9.0 + 6.0 * v2) + v3 * 6.0).sin() * sway * s0 * u, 0.0);
            let ang = (v3 * 2.0 - 1.0) * (1.2 + 5.0 * v2) * (snap * 7.0).powi(2) + if small { (v1 - 0.5) * 6.0 * u } else { 0.0 };
            // съёживается неравномерно: по одной оси сильнее, будто край закручивается
            let (ka, kb) = if k % 2 == 0 { (0.42, 0.14) } else { (0.14, 0.42) };
            let (sa, sb) = (1.0 - ka * shrink - 0.22 * u, 1.0 - kb * shrink - 0.22 * u);
            let (sn, cs) = ang.sin_cos();
            let pts: Vec<Pos2> = poly
                .iter()
                .map(|q| {
                    let d = q.to_vec2() - cen;
                    let d = vec2(d.x * sa, d.y * sb);
                    pos2(c.x + d.x * cs - d.y * sn, c.y + d.x * sn + d.y * cs)
                })
                .collect();
            let a = if small { 1.0 - smooth((u - 0.65) / 0.35) } else { fade };
            // изнанка у половины клочков чуть темнее
            let col = if k % 3 == 1 { mix(hot, Color32::BLACK, 0.14 * shrink) } else { hot };
            pnt.add(Shape::convex_polygon(pts, col.gamma_multiply(a), Stroke::NONE));
        }
        // трещины: тонкие тёмные линии бегут от места тычка к краю, пока куски ещё на месте
        if t0 < CRACK + 0.03 {
            let q = (t0 / CRACK).clamp(0.0, 1.0);
            let st = Stroke::new((s0 * 0.028).max(1.0), Color32::from_rgb(0x5c, 0x10, 0x12).gamma_multiply(0.85 * (1.0 - smooth((t0 - CRACK) / 0.03))));
            for i in 0..fr.a.len() {
                let (a, h) = (fr.a[i], fr.hits[i]);
                let (l1, l2) = ((a - fr.p).length(), (h - a).length());
                let run = q * (l1 + l2);
                if run <= l1 {
                    pnt.line_segment([fr.p, fr.p + (a - fr.p) * (run / l1.max(0.01))], st);
                } else {
                    pnt.add(Shape::line(vec![fr.p, a, a + (h - a) * ((run - l1) / l2.max(0.01))], st));
                    // поперечная трещина между соседними изломами
                    let b = fr.a[(i + 1) % fr.a.len()];
                    pnt.line_segment([a, a + (b - a) * ((run - l1) / l2.max(0.01)).min(1.0)], st);
                }
            }
        }
        // пыль: несколько крошек летят быстрее и гаснут раньше
        let dust = mix(bg, Color32::WHITE, 0.35).gamma_multiply(if tt > 0.0 { 1.0 - smooth(u / 0.7) } else { 0.0 });
        for (n, a) in [-0.6_f32, 0.4, 1.3, 2.5].into_iter().enumerate() {
            let d = vec2(a.cos(), a.sin());
            let c = c0 + d * (s0 * (0.45 + (3.0 + 0.6 * n as f32) * tau)) + grav * 0.6;
            let h = s0 * 0.028;
            let mut pts = vec![pos2(-h, -h), pos2(h, -h), pos2(h, h), pos2(-h, h)];
            place(&mut pts, Vec2::ZERO, 1.0, 0.8 + 9.0 * tau * (n as f32 - 1.5), c);
            pnt.add(Shape::convex_polygon(pts, dust, Stroke::NONE));
        }
        if hat {
            // колпак слетает отдельным куском: вверх и вправо, переворачиваясь
            let o = c0 + vec2(0.0, -s0 * 0.5) + vec2(0.55, -2.1) * (s0 * tau) + grav;
            paint_hat(pnt, o, s0, s0, 1.4 * spin, fade, vec2(0.04, -0.05) * spin);
            // гирлянда рвётся: провод разлетается обрывками, лампочки – красными и зелёными искрами
            let g = garland(Rect::from_center_size(c0, Vec2::splat(s0)), s0);
            let wa = 1.0 - smooth(u / 0.7);
            for (n, w) in g.wires.iter().enumerate() {
                let mid = w.len() / 2;
                for (h, part) in [&w[..=mid], &w[mid..]].into_iter().enumerate() {
                    let m = part[part.len() / 2];
                    let d = (m - c0).normalized();
                    let bias = 1.0 + 0.5 * (0.65 * d.x + 0.35 * d.y);
                    let c = m + d * (s0 * 1.5 * bias * tau) + grav * 0.9;
                    let mut pts: Vec<Pos2> = part.iter().map(|q| (*q - m).to_pos2()).collect();
                    place(&mut pts, Vec2::ZERO, 1.0, if (n + h) % 2 == 0 { 2.6 } else { -2.2 } * spin, c);
                    pnt.add(Shape::line(pts, Stroke::new((s0 * 0.038).max(1.2), WIRE.gamma_multiply(wa))));
                }
            }
            let a = 1.0 - smooth(u / 0.85);
            for (b, k) in g.bulbs {
                let d = (b - c0).normalized();
                let bias = 1.0 + 0.5 * (0.65 * d.x + 0.35 * d.y);
                let c = b + d * (s0 * (1.9 + 0.5 * (k % 3) as f32) * bias * tau) + grav * 0.7;
                paint_bulb(pnt, c, s0 * (1.0 - 0.45 * u), k, 1.0, a);
            }
            // нос улетает вместе с глазами
            let c = c0 + vec2(0.01, 0.2) * s0 + vec2(0.25, -2.2) * (s0 * tau) + grav * 1.15;
            pnt.circle_filled(c, s0 * 0.07, NOSE.gamma_multiply(fade));
        }
        // глаза – две белые пилюли, подлетают и падают последними
        for side in [-1.0_f32, 1.0] {
            let c = c0 + vec2(side * s0 * 0.13, 0.0) + vec2(side * 0.7 + 0.25, -1.9) * (s0 * tau) + grav * 1.15;
            pnt.add(capsule(c, s0 * 0.2, s0 * 0.08, FRAC_PI_2 + side * 3.4 * spin, Color32::WHITE.gamma_multiply(fade)));
        }
    }
}

/// Рисунок разрыва: точка удара, изломы и концы трещин, внешние клинья и внутренние клочки (все выпуклые).
struct Fracture {
    p: Pos2,
    a: Vec<Pos2>,
    hits: Vec<Pos2>,
    outer: Vec<Vec<Pos2>>,
    inner: Vec<Vec<Pos2>>,
}

/// Число 0..1 из зерна взрыва и номера.
fn h01(seed: u32, n: u32) -> f32 {
    let mut x = seed ^ n.wrapping_mul(0x9e37_79b9);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x >> 8) as f32 / 16_777_216.0
}

fn fracture(c0: Pos2, s0: f32, hit: Vec2, seed: u32) -> Fracture {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    const N: usize = 6;
    // контур скруглённого квадрата по часовой стрелке
    let (hw, rr) = (s0 * 0.5, s0 * 0.28);
    let mut out = Vec::with_capacity(20);
    for (j, (sx, sy)) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].into_iter().enumerate() {
        let ac = c0 + vec2(sx * (hw - rr), sy * (hw - rr));
        for n in 0..=4 {
            let a = PI + FRAC_PI_2 * (j as f32 + n as f32 / 4.0);
            out.push(ac + vec2(a.cos(), a.sin()) * rr);
        }
    }
    // луч из точки внутри контура: номер отрезка и расстояние
    let cast = |o: Pos2, d: Vec2| {
        let mut best = (0, s0);
        for k in 0..out.len() {
            let (s, e) = (out[k], out[(k + 1) % out.len()] - out[k]);
            let den = d.x * e.y - d.y * e.x;
            if den.abs() < 1e-6 {
                continue;
            }
            let w = s - o;
            let (t, v) = ((w.x * e.y - w.y * e.x) / den, (w.x * d.y - w.y * d.x) / den);
            if t > 0.0 && (-0.001..=1.001).contains(&v) && t < best.1 {
                best = (k, t);
            }
        }
        best
    };
    let p = c0 + hit;
    // углы неровные: пара широких клиньев и несколько узких
    let ws: [f32; N] = std::array::from_fn(|i| 0.5 + 1.1 * h01(seed, i as u32).powi(2));
    let wsum: f32 = ws.iter().sum();
    let mut ang = h01(seed, 100) * TAU;
    let (mut a, mut hits, mut segs) = (Vec::with_capacity(N), Vec::with_capacity(N), Vec::with_capacity(N));
    for (i, w) in ws.iter().enumerate() {
        let d = vec2(ang.cos(), ang.sin());
        let (_, len) = cast(p, d);
        // трещина ломается: до излома идёт прямо, дальше чуть сворачивает
        let ai = p + d * (len * (0.3 + 0.3 * h01(seed, 10 + i as u32)));
        let b = ang + (h01(seed, 20 + i as u32) - 0.5) * 0.5;
        let d2 = vec2(b.cos(), b.sin());
        let (seg, l2) = cast(ai, d2);
        a.push(ai);
        hits.push(ai + d2 * l2);
        segs.push(seg);
        ang += TAU * w / wsum;
    }
    let (mut outer, mut inner) = (Vec::with_capacity(N), Vec::with_capacity(N));
    for i in 0..N {
        let j = (i + 1) % N;
        inner.push(vec![p, a[i], a[j]]);
        let mut poly = vec![a[i], hits[i]];
        let mut k = segs[i];
        let mut guard = 0;
        while k != segs[j] && guard < out.len() {
            k = (k + 1) % out.len();
            poly.push(out[k]);
            guard += 1;
        }
        poly.push(hits[j]);
        poly.push(a[j]);
        outer.push(poly);
    }
    Fracture { p, a, hits, outer, inner }
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// Рука: скруглённый прямоугольник цвета тела, чуть светлее, с тёмным ободком – без пальцев, как само лого.
/// `ax` – насколько рука отведена от центра (доли размера): сбоку она крупнее (0.2 x 0.3), перед лицом меньше.
fn paint_hand(pnt: &Painter, c: Pos2, size: f32, bg: Color32, ax: f32, on_top: bool) {
    let k = smooth((ax - 0.25) / 0.35);
    let r = Rect::from_center_size(c, vec2(lerp(0.15, 0.2, k), lerp(0.19, 0.3, k)) * size);
    let cr = CornerRadius::same((size * lerp(0.045, 0.07, k)).round().max(2.0) as u8);
    if on_top {
        pnt.rect_filled(r.translate(vec2(0.5, 1.3)).expand(0.8), cr, Color32::from_black_alpha(46));
    }
    pnt.rect_filled(r.expand(0.9), cr, mix(bg, Color32::BLACK, 0.38));
    pnt.rect_filled(r, cr, mix(bg, Color32::WHITE, 0.16));
}

const PAPER: Color32 = Color32::from_rgb(0xea, 0xee, 0xf9);
const PAPER_DARK: Color32 = Color32::from_rgb(0xc4, 0xcb, 0xe0);
const PAPER_LINE: Color32 = Color32::from_rgb(0x5e, 0x68, 0x8e);

/// Лист в руках, четыре стадии: лист, «домик» с загнутыми углами, узкий клин, готовый самолётик.
/// `sq` – сплющивание по вертикали в момент сгиба.
fn paint_paper(pnt: &Painter, c: Pos2, size: f32, stage: usize, sq: f32) {
    if stage >= 3 {
        paint_plane(pnt, c, (size * 0.46).max(14.0), 0.0, 1.0, sq);
        return;
    }
    let at = |x: f32, y: f32| c + vec2(x, y * sq) * size;
    let line = Stroke::new(0.9, PAPER_LINE);
    let pts = match stage {
        0 => vec![at(-0.22, -0.14), at(0.22, -0.14), at(0.22, 0.14), at(-0.22, 0.14)],
        1 => vec![at(-0.22, -0.14), at(0.06, -0.14), at(0.24, 0.0), at(0.06, 0.14), at(-0.22, 0.14)],
        _ => vec![at(-0.22, -0.09), at(0.25, 0.0), at(-0.22, 0.09)],
    };
    let mut ring = pts.clone();
    ring.push(pts[0]);
    pnt.add(Shape::convex_polygon(pts, PAPER, Stroke::NONE));
    pnt.add(Shape::line(ring, line));
    match stage {
        // загнутые углы: два серых треугольника сходятся к средней линии
        1 => {
            pnt.add(Shape::convex_polygon(vec![at(0.06, -0.14), at(0.24, 0.0), at(0.06, 0.0)], PAPER_DARK, Stroke::NONE));
            pnt.add(Shape::convex_polygon(vec![at(0.06, 0.14), at(0.24, 0.0), at(0.06, 0.0)], PAPER_DARK.gamma_multiply(0.8), Stroke::NONE));
            pnt.line_segment([at(-0.22, 0.0), at(0.24, 0.0)], line);
        }
        2 => {
            pnt.line_segment([at(-0.22, 0.0), at(0.25, 0.0)], line);
        }
        _ => {
            pnt.line_segment([at(0.0, -0.14), at(0.0, 0.14)], Stroke::new(0.9, PAPER_LINE.gamma_multiply(0.5)));
        }
    }
}

/// Бумажный самолётик-стрела: светлое крыло и тёмный киль, нос смотрит по углу `ang`. `c` – середина.
/// `flat` < 1 – смят (после удара) или сплющен.
fn paint_plane(pnt: &Painter, c: Pos2, len: f32, ang: f32, alpha: f32, flat: f32) {
    let (sn, cs) = ang.sin_cos();
    let h = len * 0.5;
    let at = |x: f32, y: f32| {
        let (x, y) = (x * h * (0.55 + 0.45 * flat), y * h * flat);
        pos2(c.x + x * cs - y * sn, c.y + x * sn + y * cs)
    };
    let a = |col: Color32| col.gamma_multiply(alpha);
    // киль (нижняя, теневая часть), потом крыло
    pnt.add(Shape::convex_polygon(vec![at(1.0, 0.0), at(-0.55, 0.0), at(-0.8, 0.46)], a(PAPER_DARK), Stroke::NONE));
    pnt.add(Shape::convex_polygon(vec![at(1.0, 0.0), at(-1.0, -0.5), at(-0.55, 0.0)], a(PAPER), Stroke::NONE));
    pnt.add(Shape::line(vec![at(-1.0, -0.5), at(1.0, 0.0), at(-0.8, 0.46)], Stroke::new(0.9, a(PAPER_LINE))));
    pnt.line_segment([at(1.0, 0.0), at(-0.55, 0.0)], Stroke::new(0.8, a(PAPER_LINE)));
}

/// Сдвиг настоящего курсора на `dx`, `dy` физических пикселей от текущего места.
#[cfg(windows)]
fn os_nudge(dx: i32, dy: i32) {
    #[repr(C)]
    struct Pt {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(p: *mut Pt) -> i32;
        fn SetCursorPos(x: i32, y: i32) -> i32;
    }
    if dx == 0 && dy == 0 {
        return;
    }
    let mut p = Pt { x: 0, y: 0 };
    // SAFETY: обе функции user32 принимают простые значения; указатель на локальную структуру жив весь вызов.
    unsafe {
        if GetCursorPos(&mut p) != 0 {
            SetCursorPos(p.x + dx, p.y + dy);
        }
    }
}

#[cfg(not(windows))]
fn os_nudge(_dx: i32, _dy: i32) {}

/// Пилюля: половина длины `hl` вдоль оси под углом `ang`, радиус `rad`.
fn capsule(c: Pos2, hl: f32, rad: f32, ang: f32, col: Color32) -> Shape {
    let (sn, cs) = ang.sin_cos();
    let d = (hl - rad).max(0.0);
    let mut pts = Vec::with_capacity(12);
    for (sgn, a0) in [(1.0_f32, -std::f32::consts::FRAC_PI_2), (-1.0, std::f32::consts::FRAC_PI_2)] {
        for n in 0..=5 {
            let a = a0 + std::f32::consts::PI * n as f32 / 5.0;
            let (x, y) = (sgn * d + a.cos() * rad, a.sin() * rad);
            pts.push(pos2(c.x + x * cs - y * sn, c.y + x * sn + y * cs));
        }
    }
    Shape::convex_polygon(pts, col, Stroke::NONE)
}

const NOSE: Color32 = Color32::from_rgb(0xff, 0x24, 0x2c);

const WIRE: Color32 = Color32::from_rgb(0x2a, 0x8f, 0x55);
const WIRE_EDGE: Color32 = Color32::from_rgb(0x06, 0x22, 0x16);

/// Гирлянда намотана на само лого, как на ёлку: два витка провода наискось по лицу. Верхний идёт по лбу
/// от левого бока и уходит под опушку колпака, нижний – по подбородку под носом. Концы доходят до самого
/// силуэта и чуть за него: провод заворачивает за край. Глаза и нос свободны.
struct Garland {
    wires: [Vec<Pos2>; 2],
    /// место лампочки и её номер по ходу провода (между витками одна лампочка скрыта за спиной)
    bulbs: [(Pos2, usize); 7],
}

fn garland(body: Rect, size: f32) -> Garland {
    let rr = size * 0.28;
    // насколько силуэт отступает от бока на этой высоте (скруглённые углы)
    let edge = |v: f32| {
        let d = v.min(1.0 - v) * body.height();
        if d < rr { rr - (rr * rr - (rr - d) * (rr - d)).max(0.0).sqrt() } else { 0.0 }
    };
    let over = size * 0.03;
    // высота слева, высота справа (доли тела), лампочки вдоль витка
    let bands: [(f32, f32, &[f32]); 2] = [(0.36, 0.12, &[0.13, 0.5, 0.84]), (0.93, 0.74, &[0.12, 0.33, 0.70, 0.90])];
    let mut wires = [Vec::with_capacity(17), Vec::with_capacity(17)];
    let mut bulbs = [(body.center(), 0); 7];
    let mut nb = 0;
    for (bi, (yl, yr, ts)) in bands.into_iter().enumerate() {
        let xl = body.left() + edge(yl) - over;
        let xr = body.right() - edge(yr) + over;
        let at = |t: f32| {
            // между лампочками провод слегка провисает
            let (mut a, mut b) = (0.0, 1.0);
            for &q in ts {
                if q <= t {
                    a = q;
                } else {
                    b = q;
                    break;
                }
            }
            let sag = 0.022 * (std::f32::consts::PI * ((t - a) / (b - a).max(0.001)).clamp(0.0, 1.0)).sin();
            pos2(lerp(xl, xr, t), body.top() + body.height() * (lerp(yl, yr, t) + sag))
        };
        for n in 0..=16 {
            wires[bi].push(at(n as f32 / 16.0));
        }
        for (j, &t) in ts.iter().enumerate() {
            // провод идёт сверху справа вниз налево: номера растут в эту сторону. На нижнем витке под носом
            // лампочки нет: красный нос сам занимает место красной лампочки в чередовании
            let k = if bi == 0 { 2 - j } else { [8, 7, 5, 4][j] };
            bulbs[nb] = (at(t) + vec2(0.0, size * 0.03), k);
            nb += 1;
        }
    }
    Garland { wires, bulbs }
}

/// Гирлянда на теле: тень, провод с тёмной кромкой, лампочки с патронами. `sw` – ярость: мигают чаще.
fn paint_garland(pnt: &Painter, body: Rect, size: f32, now: f64, sw: f32) {
    let g = garland(body, size);
    let ww = (size * 0.038).max(1.2);
    let sh = vec2(0.015, 0.04) * size;
    let shadow = Color32::from_black_alpha(48);
    // тень на теле: гирлянда лежит поверх, а не нарисована на нём
    for w in &g.wires {
        pnt.add(Shape::line(w[1..w.len() - 1].iter().map(|q| *q + sh).collect(), Stroke::new(ww + 0.6, shadow)));
    }
    for w in &g.wires {
        pnt.add(Shape::line(w.clone(), Stroke::new(ww + 1.1, WIRE_EDGE)));
        pnt.add(Shape::line(w.clone(), Stroke::new(ww * 0.8, WIRE)));
        // тёмные торцы на самом краю силуэта: здесь провод уходит за спину
        for end in [w[0], w[w.len() - 1]] {
            pnt.circle_filled(end, ww * 0.95, WIRE_EDGE);
        }
    }
    let r = (size * 0.062).max(2.0);
    // раз в 7 с по проводу пробегает волна
    let run = (now % 7.0) as f32 / 1.6 * 10.0 - 1.0;
    let t = now * (1.0 + 3.0 * sw as f64);
    for (c, k) in g.bulbs {
        let kf = k as f64;
        // каждая лампочка мерцает в своём ритме
        let mut b = 0.3 + 0.7 * (0.5 + 0.5 * (t * (1.5 + 0.37 * kf) + kf * 2.4).sin() as f32);
        b = b.max((-(run - k as f32).powi(2) / 0.9).exp());
        if sw > 0.3 {
            // от злости моргают резко
            let hard = if (t * 9.0 + kf * 1.9).sin() > 0.0 { 1.0 } else { 0.2 };
            b = lerp(b, hard, sw);
        }
        pnt.circle_filled(c + sh, r * 1.05, shadow);
        // патрон между проводом и колбой
        pnt.rect_filled(Rect::from_center_size(c - vec2(0.0, r * 0.95), vec2(r * 0.9, r * 0.7)), CornerRadius::ZERO, WIRE_EDGE);
        paint_bulb(pnt, c, size, k, b, 1.0);
    }
}

/// Лампочка: ореол, тёмный ободок (чтобы красная читалась на красном теле), колба и блик.
/// Цвета строго чередуются по ходу провода: красная, зелёная. `b` – яркость 0..1.
fn paint_bulb(pnt: &Painter, c: Pos2, size: f32, k: usize, b: f32, alpha: f32) {
    let (dim, lit, rim) = if k % 2 == 0 {
        (Color32::from_rgb(0x9c, 0x12, 0x1a), Color32::from_rgb(0xff, 0x4a, 0x3a), Color32::from_rgb(0x52, 0x06, 0x0e))
    } else {
        (Color32::from_rgb(0x12, 0x6e, 0x34), Color32::from_rgb(0x3d, 0xe6, 0x6a), Color32::from_rgb(0x05, 0x34, 0x1a))
    };
    let r = (size * 0.062).max(2.0);
    let halo = lit.gamma_multiply((0.06 + 0.2 * b) * alpha);
    pnt.circle_filled(c, r * 2.1, halo);
    pnt.circle_filled(c, r * 1.5, halo);
    pnt.circle_filled(c, r + 0.6, rim.gamma_multiply(0.85 * alpha));
    let core = mix(dim, lit, b);
    pnt.circle_filled(c, r, core.gamma_multiply(alpha));
    pnt.circle_filled(c + vec2(-0.2, -0.25) * r, r * 0.45, mix(core, Color32::WHITE, 0.2 + 0.5 * b).gamma_multiply(alpha));
}

/// Колпак Санты. `o` – середина верхнего края тела, `w` – ширина тела. Мягкий конус заваливается влево
/// (справа вплотную стоит название приложения), хвост перекинут через край опушки, помпон висит у левого
/// виска. Опушка чуть шире головы и закрывает верхние 14% тела – до глаз не достаёт. Выше тела колпак
/// не больше чем на 0.20 размера (7.6 px при 38), край окна его не режет.
/// `tip` – смещение кончика в долях размера: качание и настроение.
fn paint_hat(pnt: &Painter, o: Pos2, w: f32, size: f32, ang: f32, alpha: f32, tip: Vec2) {
    let ang = ang + 0.07; // сидит чуть набекрень
    let (sn, cs) = ang.sin_cos();
    let piv = size * 0.07;
    // рисуем в зеркале: x растёт влево, в сторону помпона
    let at = |x: f32, y: f32| {
        let (x, y) = (-x * w, y * size - piv);
        pos2(o.x + x * cs - y * sn, o.y + piv + x * sn + y * cs)
    };
    let a = |c: Color32| c.gamma_multiply(alpha);
    let shadow = Color32::from_black_alpha((60.0 * alpha) as u8);
    let tv = |k: f32| tip * k * size;
    let fluff = Color32::from_rgb(0xd4, 0xd8, 0xea);
    // тень опушки на теле: колпак надет, а не приклеен
    pnt.add(capsule(at(0.0, 0.105), w * 0.46, size * 0.065, ang, shadow));
    // сам конус: покатый купол, а не треугольник; вершина смещена к помпону
    pnt.add(Shape::convex_polygon(
        vec![at(-0.42, 0.06), at(-0.36, -0.04), at(-0.16, -0.15), at(0.10, -0.20), at(0.32, -0.13), at(0.42, 0.05)],
        a(Color32::from_rgb(0xe8, 0x28, 0x38)),
        Stroke::NONE,
    ));
    // блик на правом скате
    pnt.add(Shape::convex_polygon(vec![at(-0.32, -0.03), at(-0.15, -0.13), at(0.02, -0.17), at(-0.06, -0.09), at(-0.24, 0.0)], a(Color32::from_rgb(0xf8, 0x5c, 0x62)), Stroke::NONE));
    // пушистая опушка: пилюля с бугорками по верхнему краю, низ чуть в тени
    let white = a(Color32::WHITE);
    pnt.add(capsule(at(0.0, 0.07), w * 0.52, size * 0.07, ang, a(fluff)));
    pnt.add(capsule(at(0.0, 0.06), w * 0.52, size * 0.06, ang, white));
    for x in [-0.36_f32, -0.12, 0.12, 0.36] {
        pnt.circle_filled(at(x, 0.025), size * 0.05, white);
    }
    // хвост – теневая сторона складки: перекинут через край опушки и свисает к помпону
    let tail = vec![
        at(0.12, -0.195),
        at(0.36, -0.185) + tv(0.15),
        at(0.58, -0.10) + tv(0.55),
        at(0.66, 0.05) + tv(1.0),
        at(0.57, 0.07) + tv(1.0),
        at(0.36, -0.07) + tv(0.3),
    ];
    pnt.add(Shape::convex_polygon(tail, a(Color32::from_rgb(0xb2, 0x14, 0x26)), Stroke::NONE));
    // помпон с тенью
    let pom = at(0.62, 0.11) + tv(1.0);
    let r = size * 0.08;
    pnt.circle_filled(pom + vec2(0.02, 0.035) * size, r, shadow);
    pnt.circle_filled(pom, r, a(fluff));
    pnt.circle_filled(pom + vec2(-0.012, -0.015) * size, r * 0.82, white);
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smooth(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}
