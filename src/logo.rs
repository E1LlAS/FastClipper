//! Лого FastClipper: фиолетовый квадрат с двумя глазами. Всё поведение глаз живёт здесь.
//!
//! Устройство: `react` раз в кадр решает, что лого «чувствует» (режим + эмоция),
//! `animate` доводит взгляд и позу до цели, `paint` рисует. Режим – фоновое поведение
//! (следит, отвёл взгляд, стесняется, дремлет), эмоция – короткая реакция поверх режима.
//!
//! Занятия в паузах и реакции на обработку остаются в пределах значка.
mod activities;
pub(crate) mod job_scenes;
pub(crate) mod milestones;
use crate::w::Pal;
use egui::{pos2, vec2, Color32, CornerRadius, LayerId, Order, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

// Тайминги поведения, секунды. Собраны здесь, чтобы подстраивать на глаз в одном месте.
const AWAY_MIN: f32 = 0.9; // курсор замер – через столько лого «отворачивается»
const AWAY_RND: f32 = 0.5; // плюс случайная добавка, чтобы не было механично
const SAD_AT: f32 = 13.0; // про лого забыли: грустит
const DROWSY_AT: f32 = 26.0; // ничего не происходит так долго – веки тяжелеют
const ASLEEP_AT: f32 = 38.0; // и наконец засыпает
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
const PL_MISS: f32 = 2.2;
const TRAIL: usize = 28; // точек в следе погони // после промаха: досада, руки прячутся
const LAUGH: f32 = 1.3; // смех: 9–10 толчков на 7.5 Гц, затухают
const PL_GAP: f64 = 180.0; // не чаще раза в три минуты
/// Настройка «Лого может подталкивать курсор самолётиком». Ставит app.rs при загрузке и смене настроек.
pub static NUDGE_ON: AtomicBool = AtomicBool::new(false);
/// «Спокойное лого» из настроек: следит глазами, моргает, грустит и спит, но номеров не показывает
/// (самолётик, танец, сердечко, сон при запуске).
pub static CALM: AtomicBool = AtomicBool::new(false);
/// Когда самолётик запускали в последний раз (f64 в битах): общий для всех экземпляров лого.
static PLANE_LAST: AtomicU64 = AtomicU64::new(0);
// Танец: изредка, сам по себе. Ритм 120 ударов в минуту.
const BEAT: f32 = 0.5;
const DANCE: f32 = 3.5; // семь долей
// Сердечко: изредка складывает из розового листа сердечко, показывает его, смущается и прячет за спину.
const HT_OUT: f32 = 0.35; // руки выезжают из-за спины
const HT_FRONT: f32 = 0.6; // сошлись перед собой, появился лист
const HT_FOLD: f32 = 0.3; // один сгиб; их три
const HT_RAISE: f32 = HT_FRONT + 3.0 * HT_FOLD; // сердечко готово, протягивает его зрителю
const HT_SHOW: f32 = HT_RAISE + 0.35; // держит перед собой, сердечко дважды «тукает»
const HT_BLUSH: f32 = HT_SHOW + 0.85; // проступают щёчки
const HT_SHY: f32 = HT_SHOW + 1.3; // отводит взгляд в сторону и вниз, прижимает сердечко к себе
const HT_HIDE: f32 = HT_SHY + 0.7; // прячет за спину
const HT_TAIL: f32 = 1.5; // после этого: руки убраны, щёчки тают, два быстрых моргания
const BLUSH: Color32 = Color32::from_rgb(0xff, 0x6e, 0x9c);
// Пробуждение, если программу давно не открывали: два медленных моргания, потягивание с зевком, радость.
const WK_BLINK: f32 = 0.9;
const WK_HAPPY: f32 = 0.9;
/// Сколько дней программу не открывали (f32 в битах). Ставит app.rs при запуске.
static ABSENCE: AtomicU32 = AtomicU32::new(0);
/// Пробуждение играет один раз за запуск, у первого нарисованного лого.
static WAKE_USED: AtomicBool = AtomicBool::new(false);

/// Сколько дней прошло с прошлого запуска. От трёх дней лого встречает спящим, от двух недель потягивается дольше.
pub fn set_absence(days: f32) {
    ABSENCE.store(days.max(0.0).to_bits(), Ordering::Relaxed);
}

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

fn dance_demo() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FC_LOGO_DEMO").is_some_and(|v| v == "dance"))
}

fn heart_demo() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FC_LOGO_DEMO").is_some_and(|v| v == "heart"))
}

fn wake_demo() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FC_LOGO_DEMO").is_some_and(|v| v == "wake"))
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
    activity: activities::Routine,
    reaction: milestones::Reaction,
    job_active: bool,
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
    // танец
    dn: bool,
    dn_t: f32,
    dn_var: u8, // 0 «качается и машет», 1 «диско», 2 «трясётся и крутится»
    dn_in: f32, // через сколько секунд следующий
    wink: f32,  // правый глаз подмигивает
    // сердечко
    ht: bool,
    ht_t: f32,
    ht_hide: f32,    // с какого момента прячет: HT_HIDE или раньше, если застали
    ht_dir: f32,     // в какой стороне зритель (курсор): -1 слева, 1 справа
    ht_hs: f32,      // за какой бок прячет сердечко
    ht_caught: bool, // навели курсор или кликнули посреди номера
    act_last: u8,    // какой спонтанный номер был прошлым: 1 танец, 2 сердечко
    // пробуждение после долгого отсутствия
    wk: bool,
    wk_t: f32, // меньше нуля – ещё спит
    wk_wait: f32,
    wk_long: bool,
    // самолётик
    pl: bool,
    pl_t: f32,
    pl_dur: f32,     // время полёта
    pl_from: Pos2,   // откуда вылетает (экранные точки)
    pl_target: Pos2, // куда: курсор в момент начала
    pl_th: f32,      // какой рукой бросает: -1 левой, 1 правой
    pl_hit: bool,    // курсор так и стоял – попал
    pl_rev: bool,    // месть после взрыва: щурится злее
    pl_trick: u8,    // фигура в полёте: 0 дуга, 1 петля, 2 бочка, 3 змейка, 4 горка с пике, 5 спираль у цели
    pl_top: f32,     // выше этой линии самолётик не поднимается (верх окна)
    pl_chase: bool,  // месть: самолётик гонится за живым курсором
    pl_end: u8,      // чем кончилось: 0 попал, 1 промах, 2 выдохся, 3 стукнулся о край окна
    ch_p: Pos2,      // погоня: где самолётик
    ch_a: f32,       // куда смотрит его нос
    ch_t: f32,       // сколько уже гонится
    ch_acc: f32,
    ch_n: u8,
    ch_tr: [Pos2; TRAIL], // след погони, свежие точки в начале
    ch_total: u32,        // сколько точек пути записано за всю погоню
    quiet_t: f32,    // сколько курсор почти не двигается
    pl_at: f32,      // сколько секунд покоя ждать
    revenge: f32,    // после взрыва столько секунд ищет случай отомстить
    hands: f32,      // 0 – руки за спиной, 1 – выдвинуты
    laugh_t: f32,    // сколько длится смех
    nudge_n: u8,     // сколько шагов сдвига курсора осталось
    nudge_v: Vec2,   // весь сдвиг в точках egui
    nudge_acc: Vec2, // остаток дробных пикселей
    bseed: u32, // рисунок трещин этого взрыва
    // только для эмодзи (FC_EMOJI): 1 – глаза-сердечки, 2 – слёзы ручьём, 3 – тёмные очки; в программе всегда 0
    fx: u8,
    fx_k: f32, // насколько проявилось, 0..1
    fx_t: f32, // время эффекта, с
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
    draw(ui, p, size, now, None);
}

pub fn active_logo(ui: &mut Ui, p: &Pal, size: f32, now: f64, busy: bool, clip: Option<f64>) {
    draw(ui, p, size, now, Some((busy, clip)));
}

fn draw(ui: &mut Ui, p: &Pal, size: f32, now: f64, job: Option<(bool, Option<f64>)>) {
    let (r, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    // Компактная шапка и боковая панель показывают одного и того же Фастика.
    let id = if job.is_some() { egui::Id::unique("fastik_main_state") } else { resp.id };
    let frame = ui.ctx().cumulative_frame_nr();
    let mut s = ui.ctx().data_mut(|d| d.get_temp::<State>(id)).unwrap_or_default();
    let cue = job.and_then(|_| job_scenes::prepare(ui, p, now));
    s.job_active = cue.is_some();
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
        s.activity.configure(p.scenes);
        s.think(&inp, frame, demo_on());
        if let Some((busy, clip)) = job {
            let free = (inp.focused || s.mode == Mode::Asleep) && !inp.down && !inp.clicked && !CALM.load(Ordering::Relaxed)
                && !demo_on() && !s.pl && !s.dn && !s.ht && !s.wk && !s.burst && s.hands < 0.01
                && s.rage == 0 && s.emo == Emo::None && s.mode != Mode::Drowsy;
            // В фоне разрешён только сон. Запуск ноутбука здесь переключал
            // Asleep → Watch → Asleep, потому что Watch уже требует фокуса.
            let job_scene = s.job_active;
            let show_work = busy && inp.focused;
            s.activity.step(now, show_work, clip, free && !job_scene, !inp.busy, s.still_t, inp.seed, s.mode == Mode::Asleep, !inp.hovered);
            let visible = crate::w::motion(ui) && !demo_on() && ui.input(|i| {
                i.viewport().minimized != Some(true) && i.viewport().occluded != Some(true)
            });
            let occupied = job_scene || s.pl || s.dn || s.ht || s.wk || s.burst || s.rage > 0
                || s.hands > 0.01 || matches!(s.mode, Mode::Asleep | Mode::Drowsy);
            let expressive = free && !s.activity.playing();
            let reacting = s.reaction.step(now, visible, occupied, expressive);
            if s.activity.playing() || reacting { s.wake = s.wake.min(FRAME); }
        }
    }
    // ui.painter() сам умножает цвета на прозрачность ui, поэтому затухание работает.
    let acting = cue.as_ref().filter(|_| !s.burst).and_then(job_scenes::cue_acting);
    let body = s.paint_acting(ui.painter(), r, size, p, p.festive, acting);
    if let (Some(cue), Some(body)) = (cue.as_ref(), body) && !s.burst {
        job_scenes::paint(ui, r, body, p, cue);
    } else if job.is_some() && !s.burst {
        s.reaction.paint(ui.painter(), r, p);
    }
    if s.pl && s.pl_t >= T_THROW || s.dn || s.mode == Mode::Asleep {
        // самолётик, ноты и «z z z» летят поверх всего интерфейса; слой только рисует и ввод не перехватывает
        let fx = ui.ctx().layer_painter(LayerId::new(Order::Foreground, id.with("fx")));
        if s.pl && s.pl_t >= T_THROW {
            s.paint_flight(&fx, size);
        }
        s.paint_air(&fx, r, size, p);
    }
    // гирлянда мерцает медленно: ей хватает кадра раз в 120 мс; во сне огоньки замирают
    let wake = if p.festive && size>=44. && s.mode != Mode::Asleep { s.wake.min(0.12) } else { s.wake };
    let asleep = s.mode == Mode::Asleep;
    ui.ctx().data_mut(|d| d.insert_temp(id, s));
    if asleep {
        sleep_repaint(ui);
    } else if wake.is_finite() {
        request_motion_frame(ui,wake.clamp(FRAME, 3600.0));
    }
}

fn request_motion_frame(ui:&Ui, seconds:f32) {
    // Limit only the mascot's wakeups. User input and video playback still
    // have independent clocks. Do not disturb ongoing scenes when refocusing.
    let (visible,focused)=ui.input(|i| (
        i.viewport().minimized!=Some(true) && i.viewport().occluded!=Some(true),
        i.focused,
    ));
    if !visible { return; }
    let game=crate::performance::gaming();
    let delay=if game { seconds.max(if focused {1./24.} else {1./10.}) }
        else if CALM.load(Ordering::Relaxed) { seconds.max(1./20.) } else {seconds};
    ui.ctx().request_repaint_after(Duration::from_secs_f32(delay));
}

fn sleep_repaint(ui: &Ui) {
    request_motion_frame(ui,1./60.);
}

/// По клику переключаем сценки независимо от поведения в боковой панели.
pub const HELPER_YELLOW: Color32 = Color32::from_rgb(255, 211, 77);

#[derive(Clone, Copy, Debug)]
pub struct HelperStyle {
    pub body: Color32,
    pub eyes: Color32,
}

impl HelperStyle {
    pub fn new(hex: &str, mode: usize) -> Self {
        let body = crate::w::parse_hex(hex).unwrap_or(HELPER_YELLOW);
        let rgb = egui::Rgba::from(body);
        let luminance = 0.2126 * rgb.r() + 0.7152 * rgb.g() + 0.0722 * rgb.b();
        let eyes = match mode {
            1 => Color32::BLACK,
            2 => Color32::WHITE,
            _ if luminance > 0.179 => Color32::BLACK,
            _ => Color32::WHITE,
        };
        Self { body, eyes }
    }
}

pub fn helper_preview(ui: &mut Ui, pal: &Pal, size: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    activities::helper(ui.painter(), r.center(), size, -0.5, 0., pal);
}

// Props such as the tilted phone extend beyond the mascot's idle silhouette.
const PREVIEW_SIZE: f32 = 51.;
const PREVIEW_CLEARANCE: f32 = 24.;

pub fn preview(ui: &mut Ui, p: &Pal) {
    let row = ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(PREVIEW_SIZE,64.), Sense::hover());
        ui.add_space((PREVIEW_CLEARANCE - ui.spacing().item_spacing.x).max(0.));
        if p.scenes.helper {
            helper_preview(ui, p, 26.);
            ui.add_space(6.);
        }
        ui.add(egui::Label::new(egui::RichText::new("Нажми на Фастика, чтобы посмотреть следующую сценку.")
            .font(crate::w::f(crate::w::T_TEXT)).color(p.text)).selectable(false).wrap());
        r
    });
    let r = row.inner;
    let id = ui.scope_id().with("fastik_settings_preview");
    let response = ui.interact(row.response.rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    // clicked() reads Context input. Never call it while holding data_mut.
    let clicked = response.clicked();
    let now = ui.input(|i| i.time);
    let mut st = State::default();
    st.activity = ui.ctx().data_mut(|d| {
        let a = d.get_temp_mut_or_default::<activities::Routine>(response.id);
        a.configure(p.scenes);
        a.preview(now, clicked);
        *a
    });
    response.on_hover_text("Нажми, чтобы посмотреть следующую сценку");
    if st.activity.sleeping() { st.pose.shut = 1.; sleep_repaint(ui); }
    else if st.activity.playing() { request_motion_frame(ui,FRAME); }
    st.paint(ui.painter(), r, PREVIEW_SIZE, p, p.festive);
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
        // Пропуск кадра при смене панели не прерывает жест. После долгой
        // паузы не воспроизводим запоздалый бросок или движение курсора.
        let stale = frame > self.frame + 1 && inp.now - self.last_now > 1.0;
        if !self.init || stale || inp.now < self.last_now {
            let seed = if self.rng != 0 { self.rng } else { (inp.seed ^ (inp.now * 1000.0) as u32) | 1 };
            // При возврате на вкладку сохраняем часы занятия, но не старые жесты мыши.
            let activity = if inp.now >= self.last_now { self.activity } else { Default::default() };
            let job_active = self.job_active;
            let reaction = if inp.now >= self.last_now { self.reaction } else { Default::default() };
            *self = State { init: true, rng: seed, last_now: inp.now, activity, reaction, job_active, ..Default::default() };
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
            self.dn_in = 240.0 + 240.0 * self.rnd();
            if !demo && !WAKE_USED.swap(true, Ordering::Relaxed) {
                let days = f32::from_bits(ABSENCE.load(Ordering::Relaxed));
                // не открывали хотя бы час: встречает спящим
                if days >= 1.0 / 24.0 && !CALM.load(Ordering::Relaxed) {
                    // давно не виделись: встречает спящим
                    self.wk = true;
                    self.wk_t = -1.0;
                    self.wk_long = days >= 3.0;
                    self.mode = Mode::Asleep;
                    self.still_t = ASLEEP_AT + 1.0;
                    self.pose.shut = 1.0;
                    self.pose.droop = 0.55;
                }
            }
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
        } else if demo && dance_demo() {
            // показ танца: десятки – вариант, остальное – секунда танца; 99 – обычное лого
            const T: [f32; 13] = [0.25, 1.0, 1.3, 3.2, 10.1, 10.6, 13.2, 20.6, 21.8, 22.0, 22.9, 23.2, 99.0];
            let k = ((i.now / DEMO_STEP) as usize).min(T.len() - 1);
            self.mode = Mode::Watch;
            self.dn = T[k] < 99.0;
            if self.dn {
                self.dn_var = (T[k] / 10.0) as u8;
                self.dn_t = T[k] - self.dn_var as f32 * 10.0;
            }
            self.blinking = false;
            self.blink_in = 9.0;
            self.peer_in = 9.0;
            i.ptr = None;
        } else if demo && heart_demo() {
            // показ сердечка: секунда номера; 99 – обычное лого
            const T: [f32; 13] = [0.34, 0.72, 1.02, 1.32, 1.68, 2.0, HT_SHOW + 0.46, 2.95, 3.5, HT_HIDE + 0.09, HT_HIDE + 0.2, HT_HIDE + 0.6, 99.0];
            let k = ((i.now / DEMO_STEP) as usize).min(T.len() - 1);
            self.mode = Mode::Watch;
            i.ptr = Some(pos2(520.0, 300.0));
            i.hovered = false;
            i.down = false;
            i.clicked = false;
            self.ht = T[k] < 99.0;
            if self.ht {
                self.heart_start(&i);
                self.ht_t = T[k];
            }
            self.blinking = false;
            self.blink_in = 9.0;
            self.peer_in = 9.0;
        } else if demo && wake_demo() {
            // показ пробуждения: -1 спит (летят z), дальше секунды номера; 99 – обычное лого
            const T: [f32; 13] = [-1.0, -1.0, 0.4, 1.1, 1.6, 2.0, 2.5, 2.9, 99.0, 99.0, 99.0, 99.0, 99.0];
            let k = ((i.now / DEMO_STEP) as usize).min(T.len() - 1);
            self.wk = T[k] < 99.0;
            self.wk_long = false;
            if self.wk {
                self.wk_t = T[k];
                self.wake_sync();
            } else {
                self.mode = Mode::Watch;
                self.emo = Emo::None;
                self.still_t = 0.0;
            }
            self.blinking = false;
            self.blink_in = 9.0;
            self.peer_in = 9.0;
            i.ptr = None;
        } else if demo && plane_demo() {
            // показ самолётика по шагам. До 10 – время номера; 10+x – доля полёта x; 12+y – y секунд после
            // прилёта; 99 – номер кончился
            // 20 – кадр погони (месть): виртуальный курсор едет по кругу, самолётик секунду летит за ним
            const T: [f32; 13] = [0.34, 0.72, 1.02, 1.32, 1.62, 2.4, 10.25, 10.5, 10.75, 12.06, 12.3, 20.0, 99.0];
            let k = ((i.now / DEMO_STEP) as usize).min(T.len() - 1);
            self.mode = Mode::Watch;
            i.ptr = Some(pos2(520.0, 300.0));
            i.hovered = false;
            i.down = false;
            i.clicked = false;
            if T[k] >= 99.0 {
                self.pl = false;
                self.emo = Emo::None;
            } else if T[k] >= 20.0 {
                let cur = |t: f32| pos2(430.0, 230.0) + vec2((2.4 * t + 0.5).cos(), (2.4 * t + 0.5).sin()) * 120.0;
                i.ptr = Some(cur(0.0));
                self.plane_start(&i, true);
                self.pl_t = T_THROW + 1.0;
                let d = cur(0.0) - self.pl_from;
                (self.ch_p, self.ch_a, self.ch_t, self.ch_n, self.ch_acc) = (self.pl_from, d.y.atan2(d.x), 0.0, 0, 0.0);
                for n in 1..=60 {
                    self.pl_target = cur(n as f32 / 60.0);
                    self.chase_step(self.pl_target, 1.0 / 60.0);
                }
                i.ptr = Some(self.pl_target);
                self.plane_sync();
            } else {
                self.plane_start(&i, false);
                // в показе всегда петля
                self.pl_trick = 1;
                self.pl_dur = trick_dur(1, (self.pl_target - self.pl_from).length());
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
        } else if self.swell > 0.01 || self.rage > 0 || self.pl || self.dn || self.ht || self.wk && self.wk_t >= 0.0 || self.hands > 0.005 || self.nudge_n > 0 {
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
        if !i.down && !i.clicked && ((self.activity.playing() && !self.activity.sleeping()) || self.dn || self.ht || self.pl || self.wk || self.job_active || self.emo != Emo::None || (self.mode == Mode::Asleep && (i.hovered || self.was_hov))) {
            moved = false;
            speed = 0.0;
        }
        let left = self.prev_ptr.is_some() && i.ptr.is_none();
        self.prev_ptr = i.ptr;
        self.quiet_t = if speed < 40.0 { self.quiet_t + el } else { 0.0 };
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
            let crossing_logo = i.hovered || self.was_hov;
            self.was_hov = i.hovered;
            let stirred = moved || left || i.clicked || i.down || i.ptr.is_none();
            if before < T_THROW {
                // месть не отменяется от движения: целится в живой курсор. Обычный номер – только в стоящий
                let stop = if self.pl_chase { i.clicked || i.down || i.ptr.is_none() }
                    else { i.clicked || i.down || stirred && !crossing_logo };
                if stop {
                    // прячет руки и делает вид, что ничего не было
                    self.pl = false;
                    let dx = i.dir().map_or(0.0, |d| d.x);
                    self.away_dir = if dx < -0.25 { 1.0 } else { -1.0 };
                    self.set_emo(Emo::Sorry, 0.9);
                    self.still_t = 0.0;
                    return;
                }
                if self.pl_chase {
                    if let Some(pp) = i.ptr {
                        self.pl_target = pp;
                    }
                }
            }
            if before < T_THROW && self.pl_t >= T_THROW {
                // бросок: тело подаётся вслед за рукой
                let d = (self.pl_target - i.c).normalized();
                self.kick(d * 0.05);
                self.ch_p = self.pl_from;
                self.ch_a = d.y.atan2(d.x);
                self.ch_t = 0.0;
                self.ch_n = 0;
                self.ch_acc = 0.0;
            }
            let mut landed = false;
            if self.pl_chase {
                if self.pl_t >= T_THROW && self.pl_dur > 90.0 {
                    // погоня: цель – живой курсор; ушёл из окна – место, где он вышел
                    let inside = i.ptr.filter(|pp| i.win.contains(*pp));
                    if let Some(pp) = inside {
                        self.pl_target = pp;
                    }
                    let mut left_t = el.min(0.1);
                    while left_t > 0.0 {
                        let h = left_t.min(0.017);
                        self.chase_step(self.pl_target, h);
                        left_t -= h;
                    }
                    let d = (self.pl_target - self.ch_p).length();
                    let end = if inside.is_some() && d < 10.0 {
                        Some(0)
                    } else if inside.is_none() && (d < 10.0 || !i.win.shrink(4.0).contains(self.ch_p)) {
                        Some(3)
                    } else if self.ch_t > 2.5 {
                        Some(2)
                    } else {
                        None
                    };
                    if let Some(k) = end {
                        self.pl_end = k;
                        self.pl_hit = k == 0;
                        self.pl_dur = self.pl_t - T_THROW;
                        landed = self.pl_hit;
                    }
                }
            } else {
                let timp = T_THROW + self.pl_dur;
                if before < timp && stirred {
                    self.pl_hit = false; // курсор ушёл, пока самолётик летел: промах
                    self.pl_end = 1;
                }
                landed = before < timp && self.pl_t >= timp && self.pl_hit;
            }
            let timp = T_THROW + self.pl_dur;
            if landed {
                // первый «ха» – откидывается назад
                self.kick((i.c - self.pl_target).normalized() * 0.04 + vec2(0.0, -0.03));
                let fly = if self.pl_chase { vec2(self.ch_a.cos(), self.ch_a.sin()) } else { (self.pl_target - self.pl_from).normalized() };
                let d = fly * (8.0 + 7.0 * self.rnd());
                // в погоне курсор двигаем, только если он сам уже почти стоял последние 150 мс
                if (!self.pl_chase || self.quiet_t > 0.15) && self.may_nudge(i, d) {
                    self.nudge_n = 4;
                    self.nudge_v = d;
                    self.nudge_acc = Vec2::ZERO;
                }
            }
            if !self.pl_hit && before < timp && self.pl_t >= timp {
                // не попал: плечи падают, тяжёлый вздох
                self.kick(vec2(0.0, 0.06));
                self.sigh_t = 0.0;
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
        // --- просыпается после долгого отсутствия ---
        if self.wk {
            let before = self.wk_t;
            if before < 0.0 {
                // спит, пока курсор не шевельнётся в окне; если так и не шевельнулся – проснётся сам
                self.wk_wait += el;
                if moved && i.ptr.is_some_and(|pp| i.win.contains(pp)) || i.clicked || self.wk_wait > 6.0 {
                    self.wk_t = 0.0;
                }
            } else {
                self.wk_t += el;
            }
            let s_end = WK_BLINK + self.wk_len();
            for at in [0.1, 0.55] {
                if before < at && self.wk_t >= at {
                    self.blinking = true;
                    self.blink_ph = 0.0;
                }
            }
            if before < s_end && self.wk_t >= s_end {
                self.pop(0.12); // «о, это ты!»
            }
            if self.wk_t >= s_end + WK_HAPPY {
                self.wk = false;
                self.mode = Mode::Watch;
                self.still_t = 0.0;
                self.set_emo(Emo::Happy, 0.2);
            } else {
                self.wake_sync();
            }
            self.was_hov = i.hovered;
            return;
        }
        // --- сердечко: намеренное нажатие всё ещё даёт прежнюю реакцию ---
        if self.ht {
            let before = self.ht_t;
            self.ht_t += el;
            self.still_t = 0.0;
            self.hover_t = 0.0;
            self.was_hov = i.hovered;
            let t = self.ht_t;
            if before < self.ht_hide && (i.clicked || i.down) {
                self.ht_hide = t;
                self.ht_caught = true;
                self.kick(i.dir().map_or(vec2(0.0, -0.06), |d| -d * 0.06));
                self.shake(0.025);
            } else if t < self.ht_hide {
                if before < HT_SHOW && t >= HT_SHOW {
                    self.pop(0.05); // «вот!»
                }
                if before < HT_SHY && t >= HT_SHY {
                    // застеснялось: подаётся в сторону от зрителя и чуть оседает
                    self.kick(vec2(-self.ht_dir * 0.035, 0.02));
                }
            }
            let h = self.ht_hide;
            if before < h + 1.0 && t >= h + 1.0 {
                // смаргивает смущение: два быстрых моргания
                self.blinking = true;
                self.blink_ph = 0.0;
                self.dbl = true;
            }
            if t >= h + HT_TAIL {
                self.ht = false;
            }
            return;
        }
        // --- танцует: намеренное нажатие смущает, простое наведение — нет ---
        if self.dn {
            self.dn_t += el;
            self.still_t = 0.0;
            self.was_hov = i.hovered;
            if i.clicked || i.down {
                self.dn = false;
                self.away_dir = if self.rnd() < 0.5 { -1.0 } else { 1.0 };
                self.set_emo(Emo::Sorry, 1.1);
            } else if self.dn_t >= DANCE {
                self.dn = false;
            }
            return;
        }
        let active = moved || left || i.clicked || i.down;
        let touch = i.clicked || i.down;
        let scripted = self.job_active || self.activity.playing()
            || !touch && (self.reaction.animating_face() || (self.mode == Mode::Asleep && i.hovered));
        let blanket_motion = self.activity.sleeping() && self.activity.playing() && !i.clicked && !i.down;

        // --- что-то произошло: «поймали» на том, что отвернулся, или разбудили ---
        if active && !scripted && self.emo == Emo::None {
            match self.mode {
                Mode::Away if moved && !self.activity.playing() => {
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
                // проспал больше минуты и его не трогали: просыпается не спеша –
                // моргает, потягивается, зевает и радуется, как после долгого отсутствия
                Mode::Asleep if !touch && self.still_t > ASLEEP_AT + 60.0 => {
                    self.wk = true;
                    self.wk_t = 0.0;
                    self.wk_wait = 0.0;
                    self.wk_long = self.still_t > 900.0;
                    return;
                }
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
        if active && !blanket_motion {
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
        if !scripted && i.hovered && !self.was_hov && speed > STARTLE_ENTER && self.startle_cd <= 0.0 && matches!(self.emo, Emo::None | Emo::Caught) {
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
        self.hover_t = if !scripted && i.hovered && !i.down { self.hover_t + el } else { 0.0 };
        // Подтягивание одеяла требует перерисовки, но не будит Фастика.
        let occupied = self.job_active || (self.activity.playing() && !self.activity.sleeping());
        let mode = if blanket_motion {
            Mode::Asleep
        } else if occupied {
            Mode::Watch
        } else if self.still_t > ASLEEP_AT && !occupied {
            Mode::Asleep
        } else if self.still_t > DROWSY_AT && !occupied {
            Mode::Drowsy
        } else if self.still_t > SAD_AT && !occupied {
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
        let ok = !self.job_active && !CALM.load(Ordering::Relaxed) && i.focused && !i.busy && !i.hovered && i.ptr.is_some_and(|pp| i.win.shrink(8.0).contains(pp) && (pp - i.c).length() > i.size * 1.5);
        if ok && (self.emo == Emo::None || self.revenge > 0.0 && self.emo != Emo::Sorry) && self.rage == 0 && self.peer_left <= 0.0 {
            let last = f64::from_bits(PLANE_LAST.load(Ordering::Relaxed));
            let due = !self.activity.playing() && self.mode == Mode::Away && self.still_t > self.pl_at && i.now - last > PL_GAP;
            // месть не ждёт, пока курсор встанет
            let rev = self.revenge > 0.0;
            if due || rev {
                self.plane_start(i, rev);
                self.pl_t = 0.0;
                self.revenge = 0.0;
                self.pl_at = 6.0 + 3.0 * self.rnd();
                PLANE_LAST.store(i.now.to_bits(), Ordering::Relaxed);
            }
        }
        self.dance_due(i, el);
    }

    fn wk_len(&self) -> f32 {
        if self.wk_long { 2.2 } else { 1.4 }
    }

    /// Насколько лого сейчас потянулось 0..1.
    fn wake_k(&self) -> f32 {
        if !self.wk || self.wk_t < WK_BLINK {
            return 0.0;
        }
        let k = (self.wk_t - WK_BLINK) / self.wk_len();
        if k >= 1.0 { 0.0 } else { (std::f32::consts::PI * k).sin().max(0.0).powf(0.6) }
    }

    /// Режим и эмоцию во время пробуждения задаёт его фаза.
    fn wake_sync(&mut self) {
        let t = self.wk_t;
        let (m, e) = if t < 0.0 {
            (Mode::Asleep, Emo::None)
        } else if t < WK_BLINK {
            (Mode::Drowsy, Emo::None)
        } else if t < WK_BLINK + self.wk_len() {
            (Mode::Watch, Emo::None)
        } else {
            (Mode::Watch, Emo::Happy)
        };
        self.mode = m;
        if self.emo != e {
            self.set_emo(e, 99.0);
        }
        self.still_t = match m {
            Mode::Asleep => ASLEEP_AT + 1.0,
            Mode::Drowsy => DROWSY_AT,
            _ => 0.0,
        };
    }

    /// Танец в этот миг: смещение тела (доли размера), растяжение по вертикали и поворот
    /// (1 – лицом, 0 – ребром, -1 – спиной).
    fn dance(&self) -> (Vec2, f32, f32) {
        use std::f32::consts::{PI, TAU};
        if !self.dn {
            return (Vec2::ZERO, 0.0, 1.0);
        }
        let t = self.dn_t;
        let ph = (t / BEAT).fract();
        let beat = (t / BEAT) as i32;
        // на долю тело приседает, между долями вытягивается и чуть подпрыгивает
        let c = -(TAU * ph).cos();
        let env = smooth(t / 0.2) * (1.0 - smooth((t - (DANCE - 0.25)) / 0.25));
        let mut st = 0.07 * c;
        let mut off = vec2(0.06 * (PI * t / BEAT).sin(), -0.035 * c.max(0.0));
        let mut turn = 1.0;
        match self.dn_var {
            0 => {
                if (2..4).contains(&beat) {
                    // поводит плечами: 4 раза в секунду и мягко. Прежние 12 Гц при 30 кадрах в секунду
                    // превращались в случайную дрожь
                    let k = smooth((t - 2.0 * BEAT) / 0.15) * (1.0 - smooth((t - 4.0 * BEAT + 0.15) / 0.15));
                    off.x += 0.022 * (TAU * 4.0 * t).sin() * k;
                }
                if beat >= 6 {
                    // прыжок с позой
                    off.y -= 0.12 * (PI * ph).sin();
                    st += 0.05 * (PI * ph).sin();
                }
            }
            1 => off.x = 0.055 * (PI * t / BEAT).cos(), // клонится к поднятой руке
            _ => {
                if t < 1.5 {
                    // покачивается из стороны в сторону, 3.5 раза в секунду, к обороту затихает
                    off.x = 0.03 * (TAU * 3.5 * t).sin() * (1.0 - smooth((t - 1.25) / 0.25));
                    st *= 0.6;
                } else if t < 2.5 {
                    // оборот вокруг себя: ширина проходит через ноль, со спины глаз не видно
                    turn = (TAU * smooth(t - 1.5)).cos();
                    off.x = 0.0;
                    st *= 0.3;
                } else {
                    off.x = 0.0;
                }
            }
        }
        (off * env, st * env, turn)
    }

    /// Можно ли сейчас сдвинуть настоящий курсор на `d` точек: настройка включена, окно в фокусе, человек
    /// ничего не тянет, не печатает и не держит кнопку, курсор в окне и после сдвига останется в нём.
    fn may_nudge(&self, i: &Inp, d: Vec2) -> bool {
        NUDGE_ON.load(Ordering::Relaxed) && i.focused && !i.busy && !i.down && i.ptr.is_some_and(|pp| i.win.contains(pp) && i.win.shrink(6.0).contains(pp + d))
    }

    /// Начало номера с сердечком: запоминаем, в какой стороне зритель.
    fn heart_start(&mut self, i: &Inp) {
        self.ht = true;
        self.ht_t = 0.0;
        self.ht_hide = HT_HIDE;
        self.ht_caught = false;
        self.ht_dir = if i.dir().is_some_and(|d| d.x < 0.0) { -1.0 } else { 1.0 };
        // прячет за дальний от зрителя бок; но если с той стороны край окна вплотную – за другой, иначе
        // сердечко по пути обрезалось бы
        let room = if self.ht_dir > 0.0 { i.c.x - i.win.left() } else { i.win.right() - i.c.x };
        self.ht_hs = if room < i.size * 1.4 { self.ht_dir } else { -self.ht_dir };
    }

    /// Щёчки 0..1: плавно проступают к концу показа (если застали – сразу) и тают, когда сердечко спрятано.
    fn blush(&self) -> f32 {
        if !self.ht {
            return 0.0;
        }
        let (t, h) = (self.ht_t, self.ht_hide);
        let up = smooth((t.min(h) - HT_BLUSH) / 0.45).max(if self.ht_caught { smooth((t - h) / 0.12) } else { 0.0 });
        up * (1.0 - smooth((t - h - 0.85) / 0.55))
    }

    /// Где сердечко, пока его показывают (доли размера от центра тела), и его масштаб.
    fn ht_heart(&self, t: f32) -> (Vec2, f32) {
        let fold = vec2(0.0, 0.27);
        if t < HT_RAISE {
            return (fold, 1.0);
        }
        // протягивает зрителю: сердечко выезжает вперёд (растёт) и чуть в сторону курсора
        let show = vec2(self.ht_dir * 0.05, 0.43);
        let k = smooth((t - HT_RAISE) / (HT_SHOW - HT_RAISE));
        // «тук-тук»: два удара
        let mut beat = 0.0;
        for at in [HT_SHOW + 0.35, HT_SHOW + 0.8] {
            let x = (t - at) / 0.24;
            if (0.0..1.0).contains(&x) {
                beat = (std::f32::consts::PI * x).sin().powi(2);
            }
        }
        // смутилось: сердечко опускается и «сдувается» до обычного размера, щёчки над ним остаются на виду
        let shy = smooth((t - HT_SHY) / 0.3);
        let c = fold + (show - fold) * k + (vec2(0.0, 0.45) - show) * shy;
        (c, 1.0 + 0.25 * k + 0.17 * beat - 0.22 * shy)
    }

    /// Рука в номере с сердечком до того, как оно спрятано.
    fn ht_hand(&self, s: f32, t: f32) -> (Vec2, bool) {
        let rest = vec2(s * 0.66, 0.05);
        let front = vec2(s * 0.29, 0.35);
        if t < HT_OUT {
            (rest, false)
        } else if t < HT_FRONT {
            (rest + (front - rest) * smooth((t - HT_OUT) / (HT_FRONT - HT_OUT)), true)
        } else if t < HT_RAISE {
            // сгибает так же, как самолётик: руки по очереди сходятся к середине листа
            let ph = (t - HT_FRONT) / HT_FOLD;
            let k = ph.fract();
            let tap = if k < 0.45 { (std::f32::consts::PI * k / 0.45).sin() } else { 0.0 };
            let lead = if (ph as i32 % 2 == 0) == (s < 0.0) { 1.0 } else { 0.45 };
            (front + vec2(-s * 0.12, -0.07) * (tap * lead), true)
        } else {
            // держит сердечко с боков, чуть ниже середины
            let (c, sc) = self.ht_heart(t);
            let hold = c + vec2(s * (0.10 + 0.16 * sc), 0.05);
            (front + (hold - front) * smooth((t - HT_RAISE) / (HT_SHOW - HT_RAISE)), true)
        }
    }

    /// Что сейчас в руках: место (доли размера от центра тела), масштаб, стадия (0 лист, 1 и 2 – сгибы,
    /// 3 – сердечко), рисовать ли поверх лица, сплющивание в момент сгиба.
    fn ht_item(&self) -> Option<(Vec2, f32, usize, bool, f32)> {
        let (t, h) = (self.ht_t, self.ht_hide);
        let tt = t.min(h);
        if !self.ht || tt < HT_FRONT - 0.08 {
            return None; // листа ещё нет: если застали так рано, прятать нечего
        }
        let ph = ((tt - HT_FRONT) / HT_FOLD).max(0.0);
        let stage = if tt < HT_RAISE { (ph as usize).min(2) } else { 3 };
        let (c, sc) = self.ht_heart(tt);
        if t < h {
            let k = ph.fract();
            let sq = if stage < 3 && t >= HT_FRONT && k < 0.3 { 1.0 - 0.45 * (std::f32::consts::PI * k / 0.3).sin() } else { 1.0 };
            return Some((c, sc, stage, true, sq));
        }
        // прячет: сердечко уезжает вместе с рукой вбок и за спину
        let hs = self.ht_hs;
        let k = smooth((t - h) / 0.14);
        let (hp, top) = self.hand(hs);
        let off = (c - self.ht_hand(hs, h).0) * (1.0 - k);
        let hd = self.hands.clamp(0.0, 1.0);
        Some((hp + off - vec2(hs * 0.12 * (1.0 - hd), 0.0), lerp(sc, 0.85, k), stage, top, 1.0))
    }

    /// Не пора ли выкинуть спонтанный номер (танец или сердечко): раз в 4–8 минут, когда окно в фокусе
    /// и лого никто не трогает.
    fn dance_due(&mut self, i: &Inp, el: f32) {
        self.dn_in -= el;
        if self.job_active || self.dn_in > 0.0 || CALM.load(Ordering::Relaxed) {
            return;
        }
        let ok = !self.activity.playing() && !self.pl && !self.burst && i.focused && !i.busy && !i.hovered && self.emo == Emo::None && self.rage == 0 && matches!(self.mode, Mode::Watch | Mode::Away | Mode::Idle);
        if ok {
            // таймер у танца и сердечка общий, поэтому подряд они не идут. Номера чередуются, но не строго:
            // после танца чаще сердечко, после сердечка чаще танец
            let heart = self.rnd() < match self.act_last { 1 => 0.65, 2 => 0.25, _ => 0.4 };
            if heart {
                self.heart_start(i);
                self.act_last = 2;
            } else {
                self.dn = true;
                self.dn_t = 0.0;
                self.dn_var = ((self.rnd() * 3.0) as u8).min(2);
                self.act_last = 1;
            }
            self.dn_in = 240.0 + 240.0 * self.rnd();
        } else {
            self.dn_in = 20.0; // сейчас не до танцев, попробует позже
        }
    }

    /// Начало номера: запоминаем, куда целиться, какой рукой бросать и сколько самолётику лететь.
    fn plane_start(&mut self, i: &Inp, rev: bool) {
        let target = i.ptr.unwrap_or(i.c + vec2(4.0, 2.0) * i.size);
        let dir = (target - i.c).normalized();
        self.pl = true;
        self.pl_hit = true;
        self.pl_end = 0;
        self.pl_rev = rev;
        self.pl_chase = rev;
        self.pl_target = target;
        self.pl_top = i.win.top() + 8.0;
        self.pl_th = if dir.x < 0.0 { -1.0 } else { 1.0 };
        self.pl_from = i.c + (vec2(self.pl_th * 0.64, -0.2) + dir * 0.2 + vec2(0.0, -0.13)) * i.size;
        let dist = (target - self.pl_from).length();
        // фигуру выбираем по расстоянию: на коротком пути петлю не развернуть
        let r = self.rnd();
        self.pl_trick = if rev {
            0
        } else if dist < 160.0 {
            if r < 0.5 { 0 } else { 2 }
        } else if dist < 320.0 {
            [2, 3, 1][((r * 3.0) as usize).min(2)]
        } else {
            [1, 4, 5, 3][((r * 4.0) as usize).min(3)]
        };
        // в погоне время полёта заранее неизвестно: узнаем, когда догонит или сдастся
        self.pl_dur = if rev { 99.0 } else { trick_dur(self.pl_trick, dist) };
    }

    /// Шаг погони: нос доворачивает на курсор не быстрее заданной скорости, поэтому самолётик закладывает
    /// дуги, как управляемая ракета. Вблизи цели разворот круче, иначе кружил бы вокруг неё.
    fn chase_step(&mut self, target: Pos2, dt: f32) {
        use std::f32::consts::{PI, TAU};
        let to = target - self.ch_p;
        let near = (1.0 - to.length() / 120.0).max(0.0);
        let turn = (5.5 + 10.0 * near) * dt;
        let d = (to.y.atan2(to.x) - self.ch_a + PI).rem_euclid(TAU) - PI;
        self.ch_a += d.clamp(-turn, turn);
        let speed = 300.0 + 160.0 * (self.ch_t / 0.6).min(1.0);
        self.ch_p += vec2(self.ch_a.cos(), self.ch_a.sin()) * (speed * dt);
        self.ch_t += dt;
        self.ch_acc += dt;
        if self.ch_acc >= 0.03 {
            self.ch_acc = 0.0;
            self.ch_tr.copy_within(0..TRAIL - 1, 1);
            self.ch_tr[0] = self.ch_p;
            self.ch_n = (self.ch_n + 1).min(TRAIL as u8);
            self.ch_total = self.ch_total.wrapping_add(1);
        }
    }

    /// Доля пути 0..1 в этот миг. Дуга и бочка к цели замедляются, фигуры идут ровно.
    fn plane_e(&self) -> f32 {
        let u = ((self.pl_t - T_THROW) / self.pl_dur.max(0.01)).clamp(0.0, 1.0);
        if matches!(self.pl_trick, 0 | 2) { 1.0 - (1.0 - u).powf(1.5) } else { u }
    }

    /// Точка траектории: `e` – доля пути. Любая фигура кончается носом в цели.
    fn plane_path(&self, e: f32) -> Pos2 {
        use std::f32::consts::TAU;
        let (a, b) = (self.pl_from, self.pl_target);
        let v = b - a;
        let dist = v.length().max(1.0);
        let f = v / dist;
        // n – поперёк пути, в сторону верха экрана
        let n = if f.x >= 0.0 { vec2(f.y, -f.x) } else { vec2(-f.y, f.x) };
        let bez = |c: Pos2, to: Pos2, q: f32| {
            let m = 1.0 - q;
            (a.to_vec2() * (m * m) + c.to_vec2() * (2.0 * m * q) + to.to_vec2() * (q * q)).to_pos2()
        };
        let arc = a + v * 0.5 + vec2(0.0, -(dist * 0.18).min(60.0));
        let mut p = match self.pl_trick {
            // мёртвая петля: на середине пути самолётик почти останавливается по ходу и описывает круг
            1 => {
                let q = if e < 0.3 { e / 0.3 * 0.45 } else if e < 0.7 { 0.45 + (e - 0.3) / 0.4 * 0.1 } else { 0.55 + (e - 0.7) / 0.3 * 0.45 };
                let th = TAU * smooth((e - 0.3) / 0.4);
                let r = (dist * 0.08).clamp(18.0, 34.0);
                bez(arc, b, q) + f * (r * th.sin()) + n * (r * (1.0 - th.cos()))
            }
            // бочка: путь почти прямой, самолётик покачивается и переворачивается (см. plane_roll)
            2 => bez(arc, b, e) + n * (5.0 * (TAU * smooth((e - 0.3) / 0.4)).sin()),
            // змейка: заходит на цель буквой S
            3 => a + v * e + n * ((dist * 0.12).clamp(20.0, 50.0) * (TAU * e).sin() * (1.0 - 0.5 * e)),
            // горка: набирает высоту, зависает и пикирует на цель
            4 => {
                let q = if e < 0.5 {
                    0.6 * (1.0 - (1.0 - e / 0.5).powi(2))
                } else if e < 0.68 {
                    0.6 + 0.04 * (e - 0.5) / 0.18
                } else {
                    0.64 + 0.36 * ((e - 0.68) / 0.32).powi(2)
                };
                bez(a + v * 0.6 + vec2(0.0, -(dist * 0.5).min(130.0)), b, q)
            }
            // спираль: подходит сбоку и делает виток с четвертью вокруг цели, сужаясь к ней
            5 => {
                let r0 = 26.0;
                if e < 0.55 {
                    let to = b + n * r0;
                    bez(a + (to - a) * 0.5 + vec2(0.0, -(dist * 0.15).min(50.0)) - f * 10.0, to, e / 0.55)
                } else {
                    let k = (e - 0.55) / 0.45;
                    let (r, ang) = (r0 * (1.0 - k), TAU * 1.25 * k);
                    b + n * (r * ang.cos()) + f * (r * ang.sin())
                }
            }
            _ => bez(arc, b, e),
        };
        p.y = p.y.max(self.pl_top);
        p
    }

    /// Разворот крыла в бочке: 1 – плашмя, 0 – ребром, -1 – брюхом вверх.
    fn plane_roll(&self, e: f32) -> f32 {
        if self.pl_trick == 2 { (std::f32::consts::TAU * smooth((e - 0.3) / 0.4)).cos() } else { 1.0 }
    }

    /// Где сейчас самолётик в полёте (для взгляда).
    fn plane_pos(&self) -> Pos2 {
        if self.pl_chase { self.ch_p } else { self.plane_path(self.plane_e()) }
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
        if self.dn {
            use std::f32::consts::{PI, TAU};
            let (t, k) = (self.dn_t, self.hands.clamp(0.0, 1.0));
            let ph = (t / BEAT).fract();
            let beat = (t / BEAT) as i32;
            let pump = (-(TAU * ph).cos()).max(0.0);
            let pose = match self.dn_var {
                // качает руками по очереди; в финальном прыжке обе вверх
                0 if beat >= 6 => vec2(s * 0.66, -0.4),
                0 => vec2(s * 0.68, 0.02 - pump * if (beat % 2 == 0) == (s < 0.0) { 0.36 } else { 0.08 }),
                // диско: одна рука вверх наискось, другая у бока, на каждую долю меняются
                1 => {
                    let a = smooth(0.5 + 1.2 * (PI * t / BEAT).cos());
                    let lo = vec2(s * 0.62, 0.2);
                    lo + (vec2(s * 0.76, -0.4) - lo) * if s > 0.0 { a } else { 1.0 - a }
                }
                // машет; в обороте руки уходят за тело; в конце «та-дам»
                _ if t >= 2.5 => vec2(s * 0.76, -0.12 - 0.06 * pump),
                _ => vec2(s * 0.68 * self.dance().2.abs(), 0.02 + 0.13 * (TAU * t * 2.0 + s).sin()),
            };
            return (hidden + (pose - hidden) * k, false);
        }
        if self.ht {
            let (t, h) = (self.ht_t, self.ht_hide);
            let (mut pose, mut on_top) = self.ht_hand(s, t.min(h));
            if t >= h {
                // прячет: одна рука уносит сердечко вбок, вторая просто уходит к боку;
                // за спину обе втягивает уже `hands`
                let k = smooth((t - h) / 0.14);
                let side = if s == self.ht_hs { vec2(s * 0.7, 0.1) } else { rest };
                pose += (side - pose) * k;
                on_top = on_top && k < 0.9;
            }
            return (hidden + (pose - hidden) * self.hands.clamp(0.0, 1.0), on_top);
        }
        if self.wk {
            // потягивается: руки вверх и в стороны
            let pose = rest + (vec2(s * 0.74, -0.46) - rest) * self.wake_k();
            return (hidden + (pose - hidden) * self.hands.clamp(0.0, 1.0), false);
        }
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
        let gaze_on_scene = self.job_active || self.activity.playing() || (self.ht && !self.ht_caught);
        let at_ptr = i.ptr.filter(|_| !gaze_on_scene).map_or(Vec2::ZERO, |pp| {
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
            // складывает – смотрит на руки; целится – на курсор; после броска провожает глазами самолётик
            tgt = if self.pl_t < PL_RAISE {
                vec2(0.0, 0.95)
            } else {
                let v = if self.pl_t < T_THROW { self.pl_target } else { self.plane_pos() } - i.c;
                let d = v.length();
                if d < 0.5 { Vec2::ZERO } else { v / d * (d / (d + i.size * 1.1)) }
            };
        }
        if self.dn {
            // глаза ходят за плавным покачиванием тела, мелкие движения плеч их не дёргают
            let sway = match self.dn_var {
                1 => 0.055 * (std::f32::consts::PI * self.dn_t / BEAT).cos(),
                2 => 0.0,
                _ => 0.06 * (std::f32::consts::PI * self.dn_t / BEAT).sin(),
            };
            tgt = vec2((sway * 9.0).clamp(-0.8, 0.8), -0.1);
        }
        if self.ht {
            // складывает – смотрит на руки; показывает – на зрителя; смутилось – в сторону и вниз
            let (t, h) = (self.ht_t, self.ht_hide);
            if t < HT_RAISE.min(h) {
                tgt = vec2(0.0, 0.95);
            } else if self.ht_caught && t < h + 0.2 || t < HT_BLUSH.min(h) {
                tgt = at_ptr;
            } else if t < HT_SHY.min(h) {
                // щёчки проступили: взгляд забегал – то на зрителя, то в сторону
                tgt = if ((t - HT_BLUSH) / 0.2) as i32 % 2 == 0 { vec2(-self.ht_dir * 0.75, 0.3) } else { at_ptr };
            } else if t < h + 0.9 {
                // смутилось: прячет глаза вбок и вниз, один раз робко подглядывает
                tgt = if heart_peek(t) { at_ptr * 0.6 } else { vec2(-self.ht_dir * 0.8, 0.45) };
            }
        }
        if self.wk && self.wk_t >= 0.0 && self.emo == Emo::None {
            tgt = if self.wk_t < WK_BLINK { vec2(0.0, 0.4) } else { vec2(0.0, -0.35) };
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
        // Занятия тоже используют Watch, но взгляд уже занят предметом.
        let can_peer = self.emo == Emo::None && self.mode == Mode::Watch && !gaze_on_scene && !self.dn && !self.pl && !self.wk
            && i.ptr.is_some() && !i.hovered && !i.down && pdist > 1.5;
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
                    // щурится заметно: щёлка шире, чем выше (при 38 px около 7 x 5.5 px), иначе прищур не читается
                    t.h = 0.42 - 0.05 * ((pdist - 1.5) / 6.0).clamp(0.0, 1.0);
                    t.w = 1.4;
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
            // расстроен: брови домиком, глаза опущены
            Emo::Sorry => t = Pose { h: 0.74, w: 1.22, brow: -0.85, low: 0.09, ..NEUTRAL },
            // смеётся: те же дужки, что у радости, чуть шире расставлены
            Emo::Laugh => t = Pose { happy: 1.0, spread: 0.05, ..NEUTRAL },
            Emo::None => {}
        }
        if self.pl && self.emo == Emo::None {
            if self.pl_t >= PL_RAISE + 0.2 && self.pl_t < T_THROW {
                // прицеливается: тот же прищур, что у «всматривается»; мстит – ещё и хмурится
                t = Pose { h: 0.66, w: 1.15, squint: 1.0, brow: if self.pl_rev { 0.5 } else { 0.0 }, ..NEUTRAL };
            } else if self.pl_t >= T_THROW && !self.pl_chase && self.pl_trick != 0 && self.pl_hit && self.plane_e() > 0.6 {
                // фигура удалась – гордо щурится
                t = Pose { h: 0.74, w: 1.12, squint: 1.0, ..NEUTRAL };
            } else {
                t = NEUTRAL;
            }
        }
        if self.dn {
            // на акцентах глаза дужками; в финале тоже – довольный, оба глаза одинаковые
            let (ph, beat) = ((self.dn_t / BEAT).fract(), (self.dn_t / BEAT) as i32);
            let accent = beat % 2 == 1 && ph < 0.6 || self.dn_var == 0 && beat >= 6;
            t = if accent || self.dn_t >= DANCE - 0.6 { Pose { happy: 1.0, spread: 0.04, ..NEUTRAL } } else { NEUTRAL };
        }
        if self.ht {
            let (ht, h) = (self.ht_t, self.ht_hide);
            t = if self.ht_caught && ht >= h && ht < h + 0.22 {
                Pose { h: 1.18, w: 1.25, ..NEUTRAL } // «ой!»
            } else if ht >= HT_SHY.min(h) && ht < h + 0.9 {
                // смущение: зажмуривается в дужки и опускает глаза; на миг подглядывает маленькими круглыми глазами
                if heart_peek(ht) { Pose { h: 0.6, w: 1.15, low: 0.04, ..NEUTRAL } } else { Pose { happy: 1.0, w: 1.0, low: 0.06, spread: 0.035, ..NEUTRAL } }
            } else {
                NEUTRAL
            };
        }
        if self.wk && self.wk_t >= WK_BLINK && self.emo == Emo::None {
            t = Pose { shut: 1.0, w: 1.25, ..NEUTRAL }; // зевает, зажмурившись
        }
        // подмигивание убрано: один сжатый глаз рядом с открытым выглядел как у пьяного
        let wink_to = 0.0;
        self.wink += (wink_to - self.wink) * (1.0 - (-dt * 20.0).exp());
        let hands_to = if self.pl && self.pl_t < T_THROW + self.pl_dur + self.pl_after() - 0.3 || self.dn && self.dn_t < DANCE - 0.3 || self.ht && self.ht_t < self.ht_hide + 0.4 || self.wake_k() > 0.03 { 1.0 } else { 0.0 };
        self.hands += (hands_to - self.hands) * (1.0 - (-dt * 12.0).exp());
        if self.ht && self.ht_t >= self.ht_hide {
            // сердечко прячет быстро и по часам, а не пружиной: руки уходят за спину за четверть секунды
            self.hands = self.hands.min(1.0 - smooth((self.ht_t - self.ht_hide - 0.1) / 0.22));
        }
        if i.down {
            t.h *= 0.75; // жмурится под нажатием
        }
        let fast = 1.0 - (-dt * 18.0).exp();
        let slow = 1.0 - (-dt * 3.0).exp();
        // грусть находит постепенно, а уходит сразу
        let sad = if self.mode == Mode::Sad && self.emo == Emo::None { slow } else { fast };
        let waking = self.wk && self.wk_t >= 0.0;
        let p = &mut self.pose;
        p.h += (t.h - p.h) * sad;
        p.w += (t.w - p.w) * sad;
        p.happy += (t.happy - p.happy) * fast;
        p.brow += (t.brow - p.brow) * sad;
        p.low += (t.low - p.low) * sad;
        p.squint += (t.squint - p.squint) * fast;
        // веки тяжелеют медленно, а распахиваются сразу
        p.droop += (t.droop - p.droop) * if t.droop > p.droop { slow } else { fast };
        p.shut += (t.shut - p.shut) * if t.shut > p.shut && !waking { slow } else { fast };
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
        // танец и потягивание тоже качают колпак
        let (doff, dst, _) = self.dance();
        let top = top + doff + vec2(0.0, -dst - 0.16 * self.wake_k());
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
            || self.dn
            || self.ht
            || self.wink > 0.01
            || self.wk && self.wk_t >= 0.0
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
        if matches!(self.mode, Mode::Watch | Mode::Away | Mode::Idle) {
            next = next.min(self.dn_in.max(0.05)); // кадр к началу танца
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

    fn paint(&self, pnt: &Painter, r: Rect, size: f32, pal: &Pal, hat: bool) -> Option<Silhouette> {
        self.paint_acting(pnt,r,size,pal,hat,None)
    }

    fn paint_acting(&self, pnt: &Painter, r: Rect, size: f32, pal: &Pal, hat: bool,
        acting: Option<job_scenes::Acting>) -> Option<Silhouette> {
        let (bg, eye_ink) = (pal.logo, pal.logo_eyes);
        let mut pose = if acting.is_some() {NEUTRAL} else {self.pose};
        if let Some(a) = acting {
            pose.shut = a.shut;
            pose.squint = a.squint;
            pose.droop = 0.;
            pose.brow = a.brow;
            pose.low = 0.;
            pose.happy = a.smile;
        }
        let action = acting.unwrap_or_else(|| self.reaction.expression());
        pose.happy = pose.happy.max(action.smile);
        let p = &pose;
        let show_other_props = acting.is_none();
        // ярость: краснеет и раздувается, как шарик перед тем как лопнуть. Цвет идёт впереди размера:
        // уже на второй ступени тело почти красное
        let (base, size0) = (bg, size);
        let sw = self.swell.clamp(0.0, 1.0);
        let heat = 1.0 - (1.0 - sw) * (1.0 - sw);
        let mut flash = 0.;
        let mut bg = mix(bg, HOT, heat);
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
                flash = 0.8 * u * u;
                bg = mix(bg, WHITE_HOT, flash);
                tremble *= 1.6;
            } else if t < T_GONE {
                self.paint_shards(pnt, r.center(), size * 1.2, bg, hat);
                return None;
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
                    return None;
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
        let b = self.bounce_a * rebound(self.bounce_t) + self.activity.stretch();
        // вздох: верх оседает на 1.5 px при 32 px и возвращается
        let sigh = if self.sigh_t < SIGH { (std::f32::consts::PI * (self.sigh_t / SIGH).powf(0.7)).sin().powi(2) } else { 0.0 };
        // смех: тело мелко подпрыгивает и чуть вытягивается на каждом «ха» (2 px при 38 px)
        let lb = self.laugh_beat();
        let (doff, dst, turn) = if acting.is_some(){(Vec2::ZERO,0.,1.)} else {self.dance()};
        let wkk = self.wake_k();
        let sy = 1.0 - 0.092 * action.squash + b - 0.07 * self.press - 0.05 * sigh + 0.04 * lb + dst + 0.16 * wkk;
        let sx = 1.0 + 0.071 * action.squash - b * 0.6 + 0.03 * self.press + 0.015 * sigh - 0.6 * dst - 0.05 * wkk;
        // толчок нарастает за кадр и гаснет: мгновенный скачок выглядел бы как глюк
        let kick = self.kick * ((self.kick_t * 30.0).min(1.0) * (-7.0 * self.kick_t).exp());
        let shake = (self.shake_t * 34.0).sin() * self.shake_a * (-5.0 * self.shake_t).exp();
        let wobble = self.spin_ph.sin() * 0.025 * p.spin;
        // низ остаётся на месте: квадрат «приседает», а не сжимается к центру
        let off = (self.activity.pose_offset() + action.lean) * size + (vec2(kick.x + shake + wobble, kick.y + (1.0 - sy) * 0.5 - 0.035 * lb) + tremble + doff) * size + vec2(0.0, yoff);
        let body = Rect::from_center_size(r.center() + off, vec2(size * sx * turn.abs().max(0.06), size * sy));
        let silhouette = (body, (size * 0.28) as u8);
        // руки: пока сбоку – рисуются до тела и выезжают из-под его края; перед лицом – после глаз
        let show_hands = show_other_props && self.hands > 0.01 && !self.burst;
        if show_hands {
            for s in [-1.0_f32, 1.0] {
                let (hp, on_top) = self.hand(s);
                if !on_top {
                    paint_hand(pnt, pal, body.center() + hp * size, size, bg, hp.x.abs(), None);
                }
            }
            // сердечко уже уносят за спину: оно позади тела
            if let Some((c, sc, stage, false, sq)) = self.ht_item() {
                paint_heart_paper(pnt, body.center() + c * size, size, stage, sc, sq);
            }
        }
        if show_other_props { self.activity.paint_layer(pnt, r, size, base, None, pal); }
        // Use the animated silhouette itself, including turns, squashes and jumps.
        let radius = silhouette.1;
        let glass = pal.glass && crate::w::paint_glass_mascot(pnt, pal, body, radius as f32);
        if glass {
            if heat > 0. { moving_rect(pnt, body, radius, HOT.gamma_multiply(0.65 * heat)); }
            if flash > 0. { moving_rect(pnt, body, radius, WHITE_HOT.gamma_multiply(flash)); }
        } else {
            moving_rect(pnt, body, radius, bg);
        }
        if show_other_props { self.activity.screen_light(pnt, body, (!glass).then_some(bg)); }
        if hat {
            // новогодняя тема: гирлянда обвивает тело, сверху колпак, всё двигается вместе с лого
            // The navigation mascot is only 32 pt. Keep its silhouette and
            // eyes clear even when it also carries a prop.
            if size0>=44. {
                paint_garland(pnt, body, size, self.last_now, sw, if self.dn { self.dn_t } else { -1.0 });
            }
            // грустит или спит – кончик поникает, радуется – задирается
            let tip = self.hat_lag * 1.3 + if self.hat_m > 0.0 { vec2(0.03, 0.05) } else { vec2(-0.03, 0.09) } * self.hat_m;
            // от злости колпак растягивается вширь вместе с телом, но выше не становится: над лого всего 10 px
            paint_hat(pnt, pos2(body.center().x, body.top()), body.width(), size.min(size0), 0.0, 1.0, tip);
        }

        // --- глаза ---
        let ew0 = size * 0.13;
        let eh0 = size * 0.36;
        let open = if self.blinking && show_other_props {
            let ph = self.blink_ph;
            // закрывается быстрее, чем открывается
            if ph < 0.38 { 1.0 - smooth(ph / 0.38) } else { smooth((ph - 0.38) / 0.62) }
        } else {
            1.0
        }
        .min(1.0 - p.shut)
            .min(if show_other_props { self.activity.lid_open() } else { 1. }) * (1.0 - 0.25 * sigh); // моргания не усиливают друг друга
        let (gaze, smile) = acting.map_or_else(||self.activity.expression(self.gaze), |a|(a.gaze,0.));
        let ha = p.happy.max(smile);
        // закрытый глаз – горизонтальная чёрточка 5.8 x 2.3 px, а не точка: так сон и моргание читаются в 32 px
        let w = lerp(ew0 * p.w * (1.0 + 0.4 * (1.0 - open)), size * 0.24, ha);
        let hmin = ew0 * 0.55;
        let h = lerp(lerp(hmin, eh0 * p.h * (1.0 - p.droop), open).max(hmin), size * 0.16, ha);
        // веко опускается сверху: укороченный глаз сдвигаем вниз
        let dy = eh0 * p.h * p.droop * 0.5 * (1.0 - ha) - size * 0.02 * ha;
        // новогодний красный нос оленя: между глазами и чуть ниже, за взглядом идёт слабее глаз
        let nose = pos2(body.center().x + (0.01 * sx + self.gaze.x * GAZE_X * 0.6) * size, body.center().y + (0.2 * sy + self.gaze.y * GAZE_Y * 0.6) * size);
        let face = turn >= 0.12; // в обороте спиной лица не видно
        if hat && face {
            pnt.circle_filled(nose, size * 0.14, NOSE.gamma_multiply(0.30));
        }
        // щёчки: два мягких розовых пятна под глазами, по краям лица – подальше от красного носа оленя
        let bl = self.blush();
        if bl > 0.01 && face {
            for s in [-1.0_f32, 1.0] {
                let cc = pos2(
                    body.center().x + (s * 0.3 * sx + self.gaze.x * GAZE_X * 0.6) * turn * size,
                    body.center().y + (0.2 * sy + self.gaze.y * GAZE_Y * 0.6) * size,
                );
                pnt.add(Shape::ellipse_filled(cc, vec2(0.115, 0.075) * size, BLUSH.gamma_multiply(0.38 * bl)));
                pnt.add(Shape::ellipse_filled(cc, vec2(0.085, 0.05) * size, BLUSH.gamma_multiply(0.85 * bl)));
            }
        }
        let mut eyes_at = [Rect::NOTHING; 2];
        for (k, fx) in [0.38_f32, 0.64].into_iter().enumerate() {
            if !face {
                break;
            }
            let side = if k == 0 { -1.0 } else { 1.0 };
            // подмигивает правым: он сжимается в чёрточку
            let (w, h) = if k == 1 && show_other_props { (w * (1.0 + 0.4 * self.wink), lerp(h, hmin, self.wink)) } else { (w, h) };
            let w = w * turn.min(1.0);
            // при головокружении глаза ходят по кругу в противофазе, диаметр круга 3.8 px
            let a = self.spin_ph + k as f32 * std::f32::consts::PI;
            let sp = vec2(a.cos(), a.sin()) * (p.spin * 0.06 * size);
            let c = pos2(
                body.center().x + ((fx - 0.5 + side * p.spread) * sx + gaze.x * GAZE_X) * turn * size + sp.x,
                body.center().y - self.activity.lift() * size + (gaze.y * GAZE_Y + p.low) * size + dy + sp.y,
            );
            let eye = Rect::from_center_size(c, vec2(w, h));
            eyes_at[k] = eye;
            if self.fx == 1 && self.fx_k > 0.02 {
                // влюблён: глаз сжимается, на его месте вырастает сердечко и бьётся двойным ударом
                let fk = self.fx_k;
                if fk < 0.98 {
                    let e2 = Rect::from_center_size(c, vec2(w, h) * (1.0 - fk));
                    moving_rect(pnt, e2, CornerRadius::same((e2.width() * 0.5).ceil() as u8), eye_ink);
                }
                let ph = (self.fx_t * 1.25).fract();
                let beat = (-ph * 9.0).exp() * (ph * 40.0).min(1.0) + 0.6 * (-(ph - 0.22).max(0.0) * 9.0).exp() * if ph > 0.22 { 1.0 } else { 0.0 };
                paint_heart(pnt, c + vec2(0.0, -0.01 * size), size * 0.135 * fk * (1.0 + 0.2 * beat));
                continue;
            }
            if (acting.is_some() || glass) && ha > 0.19 {
                // In the work scenes the relieved eyelid eases to a real arc.
                // Don't punch the old expression's circular notch into a tall pill.
                let arc = smooth((ha-0.19)/0.28);
                let half = size * (0.054 + 0.041*arc);
                let lift = size * (0.023 + 0.030*arc);
                let path = (0..=8).map(|i| {
                    let u = i as f32/4. - 1.;
                    pos2(c.x+u*half,c.y+lift*(1.55*u*u-0.62))
                }).collect();
                moving_rect(pnt, eye.shrink2(vec2(w*0.22,h*0.27)*arc),
                    CornerRadius::same((w*0.48).ceil() as u8),eye_ink.gamma_multiply(1.-arc));
                pnt.add(Shape::line(path,Stroke::new((size*0.059).max(1.25),eye_ink.gamma_multiply(arc))));
                continue;
            }
            let radius = lerp(w.min(h) * 0.5, 0.8, p.squint).ceil() as u8;
            if !glass || p.brow.abs() <= 0.03 {
                moving_rect(pnt, eye, radius, eye_ink);
            }
            // радость: вырезаем низ кругом цвета лого – остаётся дужка «∩» толщиной около 2 px
            if !glass && ha > 0.05 {
                pnt.circle_filled(pos2(c.x, eye.bottom() - size * 0.03), size * 0.066 * ha, bg);
            }
            // сердится: веко срезает глаз наискось, ниже у переносицы
            // грустит: то же веко, но ниже у внешнего края
            if p.brow.abs() > 0.03 {
                let depth = p.brow.abs() * h * 0.6;
                let (cl, cr) = if (side < 0.0) == (p.brow > 0.0) { (0.0, depth) } else { (depth, 0.0) };
                if glass {
                    glass_eyelid(pnt, eye, radius, cl, cr, eye_ink);
                    continue;
                }
                let (xl, xr, top) = (eye.left() - 1.0, eye.right() + 1.0, eye.top());
                pnt.add(Shape::convex_polygon(
                    vec![pos2(xl, top - 1.0), pos2(xr, top - 1.0), pos2(xr, top + cr), pos2(xl, top + cl)],
                    bg,
                    Stroke::NONE,
                ));
            }
        }
        if self.fx_k > 0.02 && face {
            let fk = self.fx_k;
            if self.fx == 1 {
                // щёчки влюблённого
                for sd in [-1.0_f32, 1.0] {
                    let cc = pos2(body.center().x + sd * 0.33 * sx * size, body.center().y + 0.22 * sy * size);
                    pnt.add(Shape::ellipse_filled(cc, vec2(0.1, 0.06) * size, BLUSH.gamma_multiply(0.8 * fk)));
                }
            }
            if self.fx == 2 {
                // слёзы ручьём: от глаза до низа лица, по ручью бегут блики
                const TEAR: Color32 = Color32::from_rgb(0x7f, 0xd4, 0xff);
                for e in eyes_at {
                    let top = e.bottom() - 1.0;
                    let bot = lerp(top, body.bottom() - 0.03 * size, fk);
                    let tw = e.width() * 0.92;
                    let st = Rect::from_min_max(pos2(e.center().x - tw * 0.5, top), pos2(e.center().x + tw * 0.5, bot));
                    pnt.rect_filled(st, CornerRadius { nw: 0, ne: 0, sw: (tw * 0.5) as u8, se: (tw * 0.5) as u8 }, TEAR);
                    for j in 0..2 {
                        let q = (self.fx_t * 1.3 + j as f32 * 0.5).fract();
                        let y = lerp(top + 1.0, bot - 2.5, q);
                        if bot - top > 5.0 {
                            pnt.rect_filled(Rect::from_center_size(pos2(e.center().x - tw * 0.12, y), vec2(tw * 0.3, 2.2)), CornerRadius::same(1), Color32::WHITE.gamma_multiply(0.8 * (1.0 - (2.0 * q - 1.0).abs()).min(1.0)));
                        }
                    }
                }
            }
            if self.fx == 3 {
                // тёмные очки съезжают сверху на глаза; по стёклам пробегает блик
                const GLASS: Color32 = Color32::from_rgb(0x15, 0x15, 0x1c);
                let drop = vec2(0.0, -(1.0 - fk) * 0.75 * size);
                let cy = (eyes_at[0].center().y + eyes_at[1].center().y) * 0.5 + 0.01 * size;
                let (lw, lh) = (0.33 * size, 0.27 * size);
                let cx = [eyes_at[0].center().x - 0.02 * size, eyes_at[1].center().x + 0.02 * size];
                let col = GLASS.gamma_multiply(smooth(fk * 2.5));
                // дужка-перекладина и переносица
                pnt.rect_filled(Rect::from_min_max(pos2(cx[0] - lw * 0.5, cy - lh * 0.5), pos2(cx[1] + lw * 0.5, cy - lh * 0.5 + 0.07 * size)).translate(drop), CornerRadius::same(2), col);
                for x in cx {
                    let lens = Rect::from_center_size(pos2(x, cy), vec2(lw, lh)).translate(drop);
                    let rr = (lh * 0.42) as u8;
                    pnt.rect_filled(lens, CornerRadius { nw: 2, ne: 2, sw: rr, se: rr }, col);
                    // блик: косая полоска, раз за цикл проходит по стеклу слева направо
                    let q = (self.fx_t * 0.9 - 0.35).fract();
                    if q < 0.45 && fk > 0.95 {
                        let u = q / 0.45;
                        let gx = lerp(lens.left() + 0.16 * lw, lens.right() - 0.16 * lw, u);
                        let (t0, b0) = (lens.top() + 0.14 * lh, lens.bottom() - 0.2 * lh);
                        let sk = 0.1 * lw;
                        let a = (std::f32::consts::PI * u).sin();
                        pnt.add(Shape::convex_polygon(vec![pos2(gx + sk - 1.3, t0), pos2(gx + sk + 1.3, t0), pos2(gx - sk + 1.3, b0), pos2(gx - sk - 1.3, b0)], Color32::WHITE.gamma_multiply(0.75 * a), Stroke::NONE));
                    }
                }
            }
        }
        if hat && face {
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
            // лист и сердечко в руках
            if let Some((c, sc, stage, true, sq)) = self.ht_item() {
                paint_heart_paper(pnt, body.center() + c * size, size, stage, sc, sq);
            }
            for s in [-1.0_f32, 1.0] {
                let (hp, on_top) = self.hand(s);
                if on_top {
                    paint_hand(pnt, pal, body.center() + hp * size, size, bg, hp.x.abs(), Some(silhouette));
                }
            }
        }
        if show_other_props { self.activity.paint_layer(pnt, r, size0, base, Some(silhouette), pal); }
        Some(silhouette)
    }

    /// Ноты вокруг танцующего лого и «z z z» над спящим.
    fn paint_air(&self, pnt: &Painter, r: Rect, size: f32, p: &Pal) {
        let c = r.center();
        if self.dn {
            let light = mix(p.accent, Color32::WHITE, 0.72);
            for n in 0..12 {
                // по ноте каждые 0.3 с, живёт секунду: всплывает, покачивается и гаснет
                let a = self.dn_t - (0.15 + 0.3 * n as f32);
                if !(0.0..1.0).contains(&a) {
                    continue;
                }
                let nf = n as f32;
                // слева до края окна всего 16 px, поэтому левые ноты почти не уходят в сторону
                let pos = if n % 2 == 0 {
                    c + vec2(0.7 * size + 24.0 * a + (a * 7.0 + nf).sin() * 3.0, -0.18 * size - 10.0 * a)
                } else {
                    c + vec2(-0.72 * size - 5.0 * a + (a * 7.0 + nf).sin() * 2.0, -0.05 * size - 13.0 * a)
                };
                let alpha = smooth(a / 0.12) * (1.0 - smooth((a - 0.55) / 0.45));
                paint_note(pnt, pos, (size * 0.085).max(3.2), 0.3 * (a * 5.0 + nf).sin(), n % 3 == 2, light, alpha);
            }
        }
        if self.mode == Mode::Asleep {
            let now = self.last_now;
            let n = (now / 0.9).floor() as i64;
            for j in 0..3 {
                // новая «z» каждые 0.9 с, живёт 2.2 с; размеры по кругу: маленькая, средняя, большая
                let idx = n - j;
                let a = ((now - idx as f64 * 0.9) / 2.6) as f32;
                if !(0.0..1.0).contains(&a) {
                    continue;
                }
                let h = (2.5 + idx.rem_euclid(3) as f32) * (0.8 + 0.5 * a) * (size / 38.0).max(0.8);
                let ph = idx.rem_euclid(7) as f32;
                // над правым верхним углом, в основном вправо, по пологой S: выше названия приложения и ниже края окна
                // улетают высоко вверх и вправо; у самого края окна не обрезаются, а скользят вдоль него
                let mut pos = r.right_top() + vec2(-6.0 + 20.0 * a + (a * 6.3 + ph).sin() * 3.0, 2.0 - 34.0 * a);
                pos.y = pos.y.max(pnt.clip_rect().top() + h + 3.0);
                let (sn, cs) = (-0.25 + 0.2 * (a * 4.0 + ph).sin()).sin_cos();
                let at = |x: f32, y: f32| pos + vec2(x * cs - y * sn, x * sn + y * cs);
                let alpha = 0.75 * smooth(a / 0.12) * (1.0 - smooth((a - 0.65) / 0.35));
                let zig = vec![at(-h * 0.8, -h), at(h * 0.8, -h), at(-h * 0.8, h), at(h * 0.8, h)];
                if !p.dark {
                    pnt.add(Shape::line(zig.clone(), Stroke::new(3.0, Color32::from_black_alpha((70.0 * alpha) as u8))));
                }
                pnt.add(Shape::line(zig, Stroke::new(1.6, p.text.gamma_multiply(alpha))));
            }
        }
    }

    /// Самолётик в полёте и его приземление: рисуется на слое поверх интерфейса, в экранных точках.
    fn paint_flight(&self, pnt: &Painter, size: f32) {
        let t = self.pl_t - T_THROW;
        let len = (size * 0.46).max(16.0);
        // пунктирный след: штрихи стоят на месте, пока самолётик улетает, и тают к хвосту
        let trail = |a: Pos2, b: Pos2, k: f32| {
            let fade = (1.0 - k).clamp(0.0, 1.0);
            pnt.line_segment([a, b], Stroke::new(1.6, Color32::from_black_alpha((60.0 * fade) as u8)));
            pnt.line_segment([a, b], Stroke::new(1.1, Color32::WHITE.gamma_multiply(0.75 * fade * fade.sqrt())));
        };
        if plane_demo() {
            // в показе курсор виртуальный: отмечаем его колечком
            pnt.circle_stroke(self.pl_target, 4.0, Stroke::new(1.0, Color32::WHITE.gamma_multiply(0.7)));
        }
        // где и под каким углом полёт кончился
        let (end, end_ang);
        if self.pl_chase {
            (end, end_ang) = (self.ch_p, self.ch_a);
            if t < self.pl_dur {
                // след – настоящий путь погони со всеми её дугами
                let n = self.ch_n as usize;
                let mut prev = self.ch_p;
                for (k, q) in self.ch_tr[..n].iter().enumerate() {
                    // чётность считаем от общего числа точек пути, чтобы штрихи не ползли за самолётиком
                    if (self.ch_total as usize + 200 - k) % 2 == 0 {
                        trail(prev, *q, k as f32 / TRAIL as f32);
                    }
                    prev = *q;
                }
                let d = vec2(self.ch_a.cos(), self.ch_a.sin());
                paint_plane(pnt, self.ch_p - d * (len * 0.5), len, self.ch_a, 1.0, 1.0);
                return;
            }
        } else {
            let tan = self.plane_path(1.0) - self.plane_path(0.97);
            (end, end_ang) = (self.pl_target, tan.y.atan2(tan.x));
            if t < self.pl_dur {
                let e = self.plane_e();
                let pos = self.plane_path(e);
                let tan = self.plane_path((e + 0.012).min(1.0)) - self.plane_path((e - 0.012).max(0.0));
                // след идёт по настоящему пути: петля оставляет петлю
                const STEP: f32 = 0.016;
                let head = (e / STEP).floor() as i32;
                for k in 0..34 {
                    let j = head - k;
                    if j < 0 {
                        break;
                    }
                    // штрихи привязаны к пути, а не к самолётику: каждый второй отрезок пуст
                    if j % 2 == 0 {
                        let (e0, e1) = (j as f32 * STEP, ((j + 1) as f32 * STEP).min(e));
                        trail(self.plane_path(e0), self.plane_path(e1), k as f32 / 34.0);
                    }
                }
                // нос самолётика, а не его середина, приходит в цель
                let ang = tan.y.atan2(tan.x) + (t * 21.0).sin() * 0.05;
                let roll = self.plane_roll(e);
                paint_plane(pnt, pos - vec2(ang.cos(), ang.sin()) * (len * 0.5), len, ang, 1.0, roll.abs().max(0.1));
                return;
            }
        }
        let tt = t - self.pl_dur;
        let dir = vec2(end_ang.cos(), end_ang.sin());
        if self.pl_end == 2 {
            // выдохся: задирает нос, зависает и, покачиваясь, падает
            let u = (tt / 0.7).clamp(0.0, 1.0);
            if u < 1.0 {
                let pos = end + dir * (10.0 * (1.0 - (1.0 - u).powi(2))) + vec2((tt * 9.0).sin() * 7.0 * u, 54.0 * u * u);
                paint_plane(pnt, pos, len, end_ang - 0.5 * (1.0 - u) + (tt * 8.0).sin() * 0.5 * u + 1.2 * u, 1.0 - u * u, 1.0);
            }
            return;
        }
        let u = (tt / 0.45).clamp(0.0, 1.0);
        // хлопок: короткие лучики от места удара (о край окна – поменьше)
        if (self.pl_hit || self.pl_end == 3) && tt < 0.25 {
            let q = tt / 0.25;
            let st = Stroke::new(1.3, Color32::WHITE.gamma_multiply(0.8 * (1.0 - q)));
            let k = if self.pl_hit { 1.0 } else { 0.6 };
            for n in 0..6 {
                let d = vec2((n as f32 * 1.05 + 0.4).cos(), (n as f32 * 1.05 + 0.4).sin());
                pnt.line_segment([end + d * (3.0 + 6.0 * q) * k, end + d * (5.0 + 11.0 * q) * k], st);
            }
        }
        if u < 1.0 {
            // самолётик сминается, отскакивает назад и падает
            let back = if self.pl_end == 3 { 26.0 } else { 16.0 };
            let pos = end - dir * (len * 0.5 + back * u) + vec2(0.0, 46.0 * u * u);
            paint_plane(pnt, pos, len * (1.0 - 0.25 * u), end_ang + 5.0 * u * u, 1.0 - u * u, 1.0 - 0.45 * smooth(u * 3.0));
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

// The header face moves fractions of a pixel per frame. Rounding each edge
// independently freezes the gaze and changes eye width as the pointer moves.
fn moving_rect(p: &Painter, rect: Rect, radius: impl Into<CornerRadius>, fill: Color32) {
    p.add(egui::epaint::RectShape::filled(rect, radius, fill).with_round_to_pixels(false));
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// Нота: овальная головка, штиль и флажок; двойная – две головки под общим ребром. Сначала тёмный ободок,
/// потом светлая заливка: читается и на тёмной теме, и на светлой.
fn paint_note(pnt: &Painter, c: Pos2, u: f32, rot: f32, double: bool, col: Color32, alpha: f32) {
    let (sn, cs) = rot.sin_cos();
    let at = |x: f32, y: f32| c + vec2(x * cs - y * sn, x * sn + y * cs) * u;
    for (grow, col) in [(1.0, Color32::from_black_alpha((170.0 * alpha) as u8)), (0.0, col.gamma_multiply(alpha))] {
        let st = Stroke::new((0.4 * u).max(1.1) + 2.0 * grow, col);
        let heads: &[(f32, f32)] = if double { &[(0.0, 0.0), (2.4, -0.4)] } else { &[(0.0, 0.0)] };
        for &(x, y) in heads {
            pnt.circle_filled(at(x, y), 0.95 * u + grow, col);
            pnt.line_segment([at(x + 0.8, y), at(x + 0.8, y - 2.7)], st);
        }
        if double {
            pnt.line_segment([at(0.8, -2.7), at(3.2, -3.1)], Stroke::new((0.7 * u).max(1.6) + 2.0 * grow, col));
        } else {
            pnt.line_segment([at(0.8, -2.7), at(1.9, -1.7)], st);
        }
    }
}

/// Сколько секунд летит самолётик: чем дальше и чем сложнее фигура, тем дольше (0.6–1.4 с).
fn trick_dur(trick: u8, dist: f32) -> f32 {
    let base = (0.5 + dist / 1600.0).clamp(0.6, 0.8);
    (base + [0.0, 0.35, 0.1, 0.2, 0.45, 0.5][trick.min(5) as usize]).min(1.4)
}

/// Рука: скруглённый прямоугольник цвета тела, чуть светлее, с тёмным ободком – без пальцев, как само лого.
/// `ax` – насколько рука отведена от центра (доли размера): сбоку она крупнее (0.2 x 0.3), перед лицом меньше.
type Silhouette = (Rect, u8);

// Горизонтальный срез скруглённого прямоугольника. Радиус ограничен узкой стороной.
fn rounded_span((rect, radius): Silhouette, y: f32) -> (f32, f32) {
    let r = (radius as f32).min(rect.width().min(rect.height()) * 0.5);
    let dy = (r - (y - rect.top()).min(rect.bottom() - y)).max(0.);
    let inset = r - (r*r - dy*dy).max(0.).sqrt();
    (rect.left() + inset, rect.right() - inset)
}

// Draw only the visible part of the eye. An opaque triangular mask in the
// flat logo colour would cover the wallpaper above a tilted eyelid.
fn glass_eyelid(pnt: &Painter, eye: Rect, radius: u8, left: f32, right: f32, ink: Color32) {
    const STEPS: usize = 16;
    let vertical = Rect::from_min_max(pos2(eye.top(), eye.left()), pos2(eye.bottom(), eye.right()));
    let mut contour = Vec::with_capacity(2 * (STEPS + 1));
    for i in 0..=2 * STEPS + 1 {
        let fraction = i.min(2 * STEPS + 1 - i) as f32 / STEPS as f32;
        let x = lerp(eye.left(), eye.right(), fraction);
        let (top, bottom) = rounded_span((vertical, radius), x);
        let fraction = (x - eye.left() + 1.) / (eye.width() + 2.);
        let top = top.max(eye.top() + lerp(left, right, fraction));
        if top <= bottom && (i <= STEPS || top < bottom) {
            contour.push(pos2(x, if i <= STEPS { top } else { bottom }));
        }
    }
    if contour.len() >= 3 {
        pnt.add(Shape::convex_polygon(contour, ink, Stroke::NONE));
    }
}

// Кайма остаётся внутри фактического силуэта даже в прыжке и у скруглённых углов.
fn hand_overlap(hand: Silhouette, body: Silhouette, width: f32) -> Vec<Pos2> {
    // Сравниваем расстояние между внутренними прямоугольниками со суммой радиусов.
    let core = |(r, radius): Silhouette| {
        let d = (radius as f32).min(r.width().min(r.height()) * 0.5);
        (r.shrink(d), d)
    };
    let (a, ra) = core(hand);
    let (b, rb) = core(body);
    let gap = ((a.center() - b.center()).abs() - (a.size() + b.size()) * 0.5).max(Vec2::ZERO);
    if !hand.0.intersect(body.0).is_positive() || (ra + rb > 0. && gap.length_sq() >= (ra + rb).powi(2)) {
        return Vec::new();
    }
    let outer = (hand.0.expand(width), hand.1.saturating_add(width.round() as u8));
    let area = outer.0.intersect(body.0);
    let mut points = Vec::with_capacity(26);
    for (i,step) in (0..=12).chain((0..=12).rev()).enumerate() {
        let y = area.top() + area.height() * step as f32 / 12.;
        let (a,b) = rounded_span(outer,y);
        let (c,d) = rounded_span(body,y);
        let (left,right) = (a.max(c), b.min(d));
        if left <= right { points.push(pos2(if i < 13 {right} else {left}, y)); }
    }
    points
}

fn hand_fill(pnt: &Painter, pal: &Pal, rect: Rect, radius: u8, bg: Color32, body: Option<Silhouette>, size: f32) {
    if crate::w::paint_glass_mascot(pnt, pal, rect, radius as f32) { return; }
    if let Some(body) = body {
        let points = hand_overlap((rect, radius), body, (size * 0.013).clamp(0.55, 1.15));
        if points.len() >= 3 {
            pnt.add(Shape::convex_polygon(points, mix(bg, Color32::BLACK, 0.42), Stroke::NONE));
        }
    }
    let fill = if body.is_some() { mix(bg, Color32::WHITE, 0.18) } else { bg };
    pnt.rect_filled(rect, CornerRadius::same(radius), fill);
}

fn paint_hand(pnt: &Painter, pal: &Pal, c: Pos2, size: f32, bg: Color32, ax: f32, body: Option<Silhouette>) {
    let k = smooth((ax - 0.25) / 0.35);
    let r = Rect::from_center_size(c, vec2(lerp(0.15, 0.2, k), lerp(0.19, 0.3, k)) * size);
    // по целым пикселям: иначе края размыты, а тёмная кайма выглядела как свечение
    let r = Rect::from_min_max(pos2(r.min.x.round(), r.min.y.round()), pos2(r.max.x.round(), r.max.y.round()));
    let cr = CornerRadius::same((size * lerp(0.045, 0.07, k)).round().max(2.0) as u8);
    hand_fill(pnt, pal, r, cr.nw, bg, body, size);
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

/// Миг, когда смутившееся лого подглядывает на зрителя.
fn heart_peek(t: f32) -> bool {
    t >= HT_SHY + 0.36 && t < HT_SHY + 0.56
}

const HEART: Color32 = Color32::from_rgb(0xff, 0x5c, 0x86);
const HEART_DARK: Color32 = Color32::from_rgb(0xe2, 0x35, 0x66);
const HEART_BACK: Color32 = Color32::from_rgb(0xff, 0xc9, 0xd8); // изнанка листа
const HEART_LINE: Color32 = Color32::from_rgb(0x7d, 0x16, 0x3a);

/// Розовый лист в руках: лист, «галстук» с подогнутыми нижними углами, угловатое сердечко с загнутыми
/// верхними углами и готовое сердечко. `sc` – масштаб, `sq` – сплющивание по вертикали в момент сгиба.
fn paint_heart_paper(pnt: &Painter, c: Pos2, size: f32, stage: usize, sc: f32, sq: f32) {
    if stage >= 3 {
        paint_heart(pnt, c, (size * 0.175).max(6.0) * sc);
        return;
    }
    let at = |x: f32, y: f32| c + vec2(x, y * sq) * (size * sc);
    let line = Stroke::new(0.9, HEART_LINE);
    let fill = |pts: Vec<Pos2>, col: Color32| {
        let mut ring = pts.clone();
        ring.push(pts[0]);
        pnt.add(Shape::convex_polygon(pts, col, Stroke::NONE));
        pnt.add(Shape::line(ring, line));
    };
    match stage {
        0 => {
            fill(vec![at(-0.22, -0.14), at(0.22, -0.14), at(0.22, 0.14), at(-0.22, 0.14)], HEART);
            pnt.line_segment([at(0.0, -0.14), at(0.0, 0.14)], Stroke::new(0.9, HEART_LINE.gamma_multiply(0.5)));
        }
        // нижние углы подогнуты к середине: остриё вниз, на сгибах видна светлая изнанка
        1 => {
            fill(vec![at(-0.22, -0.14), at(0.22, -0.14), at(0.22, 0.0), at(0.0, 0.17), at(-0.22, 0.0)], HEART);
            pnt.add(Shape::convex_polygon(vec![at(-0.22, 0.0), at(0.0, 0.0), at(0.0, 0.17)], HEART_BACK, Stroke::NONE));
            pnt.add(Shape::convex_polygon(vec![at(0.22, 0.0), at(0.0, 0.0), at(0.0, 0.17)], HEART_BACK.gamma_multiply(0.85), Stroke::NONE));
            pnt.line_segment([at(-0.22, 0.0), at(0.22, 0.0)], line);
        }
        // верхние углы загнуты, сверху вырез: уже сердечко, но ещё угловатое
        _ => {
            fill(vec![at(0.0, -0.08), at(-0.08, -0.15), at(-0.18, -0.15), at(-0.23, -0.04), at(0.0, 0.17)], HEART);
            fill(vec![at(0.0, -0.08), at(0.08, -0.15), at(0.18, -0.15), at(0.23, -0.04), at(0.0, 0.17)], HEART_DARK);
        }
    }
}

/// Сердечко: две круглые доли и клин к острию, правая половина темнее – как сложенная пополам бумага.
/// Сначала тёмный ободок, потом заливка: читается и на теле лого, и на тёмном, и на светлом фоне.
/// `c` – точка между долями, `hw` – полуширина.
fn paint_heart(pnt: &Painter, c: Pos2, hw: f32) {
    for grow in [1.0_f32, 0.0] {
        let r = 0.53 * hw + grow;
        let tip = c + vec2(0.0, 0.92 * hw + grow * 1.5);
        let mid = c + vec2(0.0, -0.3 * hw);
        for s in [-1.0_f32, 1.0] {
            let cc = c + vec2(s * 0.47, -0.3) * hw;
            // точка, где клин касается доли
            let v = tip - cc;
            let a = v.y.atan2(v.x) - s * (r / v.length()).min(1.0).acos();
            let tan = cc + vec2(a.cos(), a.sin()) * r;
            let col = if grow > 0.0 {
                HEART_LINE
            } else if s < 0.0 {
                HEART
            } else {
                HEART_DARK
            };
            pnt.circle_filled(cc, r, col);
            pnt.add(Shape::convex_polygon(vec![tip, tan, cc, mid], col, Stroke::NONE));
        }
    }
    // блик на светлой доле
    pnt.circle_filled(c + vec2(-0.55, -0.48) * hw, (0.13 * hw).max(0.7), Color32::WHITE.gamma_multiply(0.85));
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
fn paint_garland(pnt: &Painter, body: Rect, size: f32, now: f64, sw: f32, beat: f32) {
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
    // режимы общие с гирляндой окна (crate::w::garland_glow); в танце по проводу бежит волна на каждую долю
    let t = now * (1.0 + 3.0 * sw as f64);
    let total = g.bulbs.len();
    for (c, k) in g.bulbs {
        let kf = k as f64;
        let mut b = crate::w::garland_glow(now, k, total);
        if beat >= 0.0 {
            let run = (beat / BEAT).fract() * 9.0;
            b = b.max((-(run - k as f32).powi(2) / 0.9).exp());
        }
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

fn rebound(t: f32) -> f32 {
    (-6.5 * t).exp() * (21.0 * t).sin()
}

fn smooth(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

// ---------- эмодзи: кадры для пака (FC_EMOJI) ----------
// Фастик проигрывает свои настоящие реакции: ввод подделывается (курсор, наведение, клики), а всё остальное
// считает тот же код, что и в программе. Состояние каждый раз считается с нуля, поэтому кадр зависит только от времени.

pub struct Emoji {
    pub name: &'static str,
    pub cell: f32,  // сторона клетки в точках; лого в ней всегда 38
    pub dur: f32,   // длина ролика, с
    pub speed: f32, // во сколько раз сценарий идёт быстрее настоящего времени
    pub festive: bool,
    pub off: (f32, f32),
}

const fn em(name: &'static str, cell: f32, dur: f32, speed: f32, off: (f32, f32)) -> Emoji {
    Emoji { name, cell, dur, speed, festive: false, off }
}

pub const EMOJI: &[Emoji] = &[
    em("look", 52.0, 2.6, 1.0, (0.0, 0.0)),
    em("blink", 52.0, 2.6, 1.0, (0.0, 0.0)),
    em("happy", 52.0, 2.4, 1.0, (0.0, 2.0)),
    em("wow", 52.0, 2.5, 1.0, (0.0, 2.0)),
    em("dizzy", 52.0, 3.0, 1.1, (0.0, 2.0)),
    em("annoyed", 52.0, 2.4, 1.0, (0.0, 0.0)),
    em("rage", 58.0, 3.0, 1.37, (0.0, 0.0)),
    em("boom", 68.0, 3.0, 1.47, (0.0, 0.0)),
    em("shy", 52.0, 2.8, 1.0, (0.0, 0.0)),
    em("sad", 52.0, 3.0, 1.13, (0.0, 1.0)),
    em("sleep", 60.0, 2.7, 1.0, (-6.0, 7.0)),
    em("wake", 68.0, 3.0, 1.23, (0.0, 5.0)),
    em("sorry", 52.0, 2.4, 1.0, (0.0, 0.0)),
    em("laugh", 52.0, 2.1, 1.0, (0.0, 1.0)),
    em("peer", 52.0, 2.6, 1.0, (0.0, 0.0)),
    em("dance1", 74.0, 3.0, 1.35, (0.0, 3.0)),
    em("dance2", 74.0, 3.0, 1.35, (0.0, 3.0)),
    em("dance3", 74.0, 3.0, 1.35, (0.0, 3.0)),
    em("love", 52.0, 2.6, 1.0, (0.0, 2.0)),
    em("cry", 52.0, 2.8, 1.0, (0.0, 1.0)),
    em("cool", 54.0, 2.8, 1.0, (0.0, 3.0)),
    em("heart", 62.0, 3.0, 1.7, (0.0, -1.0)),
    em("plane", 68.0, 3.0, 1.8, (-5.0, 3.0)),
    Emoji { name: "newyear", cell: 62.0, dur: 2.6, speed: 1.0, festive: true, off: (1.0, 6.0) },
    Emoji { name: "newyear_dance", cell: 74.0, dur: 3.0, speed: 1.35, festive: true, off: (-2.0, 7.0) },
];

/// Кадр эмодзи номер `k` на секунде ролика `t`.
pub fn emoji_frame(pnt: &Painter, cell: Rect, p: &Pal, k: usize, t: f32) {
    const S: f32 = 38.0;
    const H: f64 = 1.0 / 60.0;
    const PRE: f64 = 1.5; // разгон: к началу ролика всё успокоилось
    let e = &EMOJI[k];
    NUDGE_ON.store(false, Ordering::Relaxed);
    WAKE_USED.store(true, Ordering::Relaxed);
    PLANE_LAST.store(0f64.to_bits(), Ordering::Relaxed);
    let c = cell.center() + vec2(e.off.0, e.off.1);
    let r = Rect::from_center_size(c, vec2(S, S));
    let win = Rect::from_center_size(c, vec2(4000.0, 4000.0));
    let mut s = State::default();
    let steps = ((PRE + (t * e.speed) as f64) / H).round() as i64;
    let mut prev = -PRE as f32 - 1.0;
    for j in 0..=steps {
        let tt = (j as f64 * H - PRE) as f32;
        // 189 = 0.9 * 210: «z» во сне начинают цикл ровно с начала ролика
        let mut i = Inp { ptr: Some(c), hovered: false, down: false, clicked: false, c, size: S, now: 189.0 + j as f64 * H - PRE, seed: 77 + k as u32, win, focused: true, busy: false, ppp: 1.0 };
        if j > 0 {
            s.scene(e.name, &mut i, tt, prev);
        }
        s.think(&i, j as u64 + 1, false);
        prev = tt;
    }
    // эффекты, которых в программе нет: проявляются после 0.25 с и уходят к концу ролика, чтобы круг замыкался
    let fx = match e.name {
        "love" => 1,
        "cry" => 2,
        "cool" => 3,
        _ => 0,
    };
    if fx > 0 {
        let k = smooth((t - 0.25) / 0.35) * (1.0 - smooth((t - (e.dur - 0.6)) / 0.35));
        s.fx = fx;
        s.fx_k = k;
        s.fx_t = t;
        match fx {
            2 => {
                s.pose.brow = -0.85 * k;
                s.pose.low = 0.02 * k;
            }
            3 => s.pose.h = lerp(1.0, 0.5, k),
            _ => {}
        }
    }
    let pnt = pnt.with_clip_rect(cell);
    s.paint(&pnt, r, S, p, e.festive);
    if s.pl && s.pl_t >= T_THROW {
        s.paint_flight(&pnt, S);
    }
    s.paint_air(&pnt, r, S, p);
}

impl State {
    fn blink_now(&mut self, dbl: bool) {
        self.blinking = true;
        self.blink_ph = 0.0;
        self.dbl = dbl;
    }

    /// Поддельный ввод сценария на шаге `tt` (секунды сценария; меньше нуля – разгон). `prev` – время прошлого шага.
    fn scene(&mut self, name: &str, i: &mut Inp, tt: f32, prev: f32) {
        let at = |x: f32| prev < x && tt >= x;
        let within = |a: f32, b: f32| tt >= a && tt < b;
        let sz = i.size;
        // случайной жизни в ролике нет: моргания, танцы и самолётики только по сценарию
        if self.blink_in > 0.5 {
            self.blink_in = 9.0;
        }
        self.dn_in = 999.0;
        self.peer_in = 99.0;
        self.pl_at = 999.0;
        self.revenge = 0.0;
        let mut hold = true; // не отворачиваться от скуки
        let mut click = false;
        match name {
            "look" => {
                let k = smooth(tt.min(2.6 - tt) / 0.4);
                let a = tt / 2.6 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                i.ptr = Some(i.c + vec2(a.cos(), a.sin()) * sz * 4.0 * k);
            }
            "blink" => {
                if within(0.35, 1.05) {
                    i.ptr = Some(i.c + vec2(-4.0, 0.5) * sz);
                } else if within(1.25, 1.95) {
                    i.ptr = Some(i.c + vec2(4.0, 0.5) * sz);
                }
                if at(0.2) || at(1.15) {
                    self.blink_now(false);
                }
                if at(2.05) {
                    self.blink_now(true);
                }
            }
            "happy" | "newyear" => click = at(0.25) || at(1.15),
            "wow" => click = at(0.2) || at(0.5) || at(0.8),
            "dizzy" => click = at(0.15) || at(0.4) || at(0.65) || at(0.9) || at(1.15),
            "annoyed" => {
                if at(0.2) {
                    self.set_emo(Emo::Annoyed, 1.5);
                    self.shake(0.06);
                }
            }
            "rage" => {
                if at(0.1) {
                    self.set_emo(Emo::Annoyed, 9.0);
                    self.shake(0.06);
                }
                click = at(0.3) || at(0.55) || at(0.8) || at(1.05);
                if at(3.3) {
                    self.emo_dur = 0.0;
                }
            }
            "boom" => {
                if at(0.1) {
                    self.set_emo(Emo::Annoyed, 9.0);
                    self.shake(0.06);
                }
                click = at(0.25) || at(0.45) || at(0.65) || at(0.85) || at(1.05);
                // пустое место держим недолго: в ролике три секунды
                if self.burst && self.burst_t > T_GONE + 0.35 && self.burst_t < T_BACK - 0.2 {
                    self.burst_t = T_BACK - 0.15;
                }
                if !self.burst && self.emo == Emo::Sorry && self.emo_dur > 0.5 {
                    self.emo_dur = 0.5;
                }
            }
            "shy" => {
                if within(0.2, 1.9) {
                    i.hovered = true;
                    i.ptr = Some(i.c + vec2(0.25, 0.15) * sz);
                }
                if at(0.25) {
                    self.hover_t = SHY_AT + 0.01;
                }
            }
            "sad" => {
                if within(0.3, 2.3) {
                    hold = false;
                    self.still_t = self.still_t.max(SAD_AT + 0.2);
                }
                if at(0.9) {
                    self.sigh_in = 0.0;
                }
                if at(2.3) {
                    i.ptr = Some(i.c + vec2(5.0, 0.0)); // про него вспомнили
                }
            }
            "sleep" => {
                hold = false;
                self.still_t = self.still_t.max(ASLEEP_AT + 1.0);
            }
            "wake" => {
                if tt < 0.3 {
                    hold = false;
                    self.still_t = self.still_t.max(ASLEEP_AT + 1.0);
                }
                if at(0.3) {
                    self.wk = true;
                    self.wk_t = 0.0;
                    self.wk_wait = 0.0;
                    self.wk_long = false;
                }
            }
            "startled" => {
                if within(0.2, 0.3) {
                    i.ptr = Some(i.c + vec2(5.0, -3.0) * sz);
                } else if within(0.3, 1.3) {
                    i.hovered = true;
                    i.ptr = Some(i.c + vec2(0.3, -0.2) * sz);
                }
            }
            "caught" => {
                if at(0.0) {
                    self.away_at = 0.3;
                }
                hold = !within(0.0, 1.5);
                if at(1.5) {
                    i.ptr = Some(i.c + vec2(5.0, 0.0));
                }
            }
            "sorry" => {
                if at(0.2) {
                    self.away_dir = -1.0;
                    self.set_emo(Emo::Sorry, 1.3);
                }
            }
            "love" => {
                if at(0.4) || at(1.2) {
                    self.pop(0.07);
                }
            }
            "cry" => {
                if at(0.7) || at(1.5) {
                    self.sigh_t = 0.0;
                    self.kick(vec2(0.0, 0.03));
                }
            }
            "cool" => {
                if at(0.75) {
                    self.kick(vec2(0.0, 0.035));
                }
            }
            "laugh" => {
                if at(0.2) {
                    self.laugh();
                }
            }
            "peer" => {
                if within(0.15, 1.9) {
                    i.ptr = Some(i.c + vec2(9.0, 4.0) * sz);
                }
                if at(0.3) {
                    self.peer_left = 1.3;
                    self.peer_dur = 1.3;
                    self.peer_take = true;
                }
            }
            "dance1" | "dance2" | "dance3" | "newyear_dance" => {
                if at(0.15) {
                    self.dn = true;
                    self.dn_t = 0.0;
                    self.dn_var = match name {
                        "dance2" => 1,
                        "dance3" => 2,
                        _ => 0,
                    };
                }
            }
            "heart" => {
                i.ptr = Some(i.c + vec2(3.0, 2.0) * sz);
                if at(0.1) {
                    self.heart_start(i);
                    self.ht_hide = HT_SHY + 0.1;
                }
            }
            "plane" => {
                i.ptr = Some(i.c + vec2(3.0, -1.0) * sz);
                if at(0.1) {
                    self.plane_start(i, false);
                    self.pl_trick = 0;
                    self.pl_dur = trick_dur(0, (self.pl_target - self.pl_from).length());
                    self.pl_t = 0.0;
                }
            }
            _ => {}
        }
        if click {
            i.clicked = true;
            i.hovered = true;
        }
        if hold {
            self.still_t = 0.0;
        }
    }
}

#[cfg(test)]
mod helper_tests {
    use super::*;

    #[test]
    fn settings_phone_never_obscures_the_helper_or_caption() {
        let ctx = egui::Context::default();
        let p = crate::w::configured("dark", &crate::store::Config::default());
        let r = Rect::from_center_size(pos2(80., 80.), vec2(PREVIEW_SIZE, 64.));
        let mut st = State::default();
        st.activity.configure(p.scenes);
        st.activity.preview(0., true);
        assert!(st.activity.playing());
        let mut max_right = r.right();
        // Inspect both the outward swing and its mirrored return.
        for i in 0..=96 {
            for t in [i as f64 / 120., 17.8 - i as f64 / 120.] {
                st.activity.preview(t.min(17.799), false);
                let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    st.paint(ui.painter(), r, PREVIEW_SIZE, &p, false);
                });
                out.textures_delta.clear();
                for shape in out.shapes {
                    max_right = max_right.max(shape.shape.visual_bounding_rect().right());
                }
            }
        }
        assert!(max_right > r.right() + 8., "check the swing, not just the resting body");
        assert!(max_right + 2. <= r.right() + PREVIEW_CLEARANCE, "right edge {max_right}");
    }

    #[test]
    fn glass_covers_both_mascots_and_keeps_scene_poses_and_eye_geometry() {
        let ctx = egui::Context::default();
        let mut cfg = crate::store::Config::default();
        cfg.glass_wallpaper = "black".into();
        let mut poses = None;
        for theme in ["dark", "glass_dark", "glass_light"] {
            let p = crate::w::configured(theme, &cfg);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let painter = ui.painter();
                let state = State::default();
                let header = Rect::from_center_size(pos2(48., 48.), Vec2::splat(32.));
                let scene = Rect::from_center_size(pos2(128., 48.), Vec2::splat(40.));
                let acting = job_scenes::Acting { squash: 0.6, lean: vec2(-0.1, 0.14), brow: 0.5,
                    ..Default::default() };
                let bodies = [
                    state.paint(painter, header, 32., &p, false).unwrap(),
                    state.paint_acting(painter, scene, 40., &p, false, Some(acting)).unwrap(),
                ];
                assert_eq!(poses.get_or_insert(bodies), &bodies);
                activities::helper(painter, pos2(185., 48.), 18., 0., 0., &p);
            });
            out.textures_delta.clear();
            let mut glass = 0;
            let mut solid = 0;
            let mut eyes = 0;
            let mut helper = 0;
            let mut helper_eyes = 0;
            for shape in &out.shapes {
                match &shape.shape {
                    Shape::Callback(_) => glass += 1,
                    Shape::Rect(r) if r.rect.center().x > 170. && r.fill == p.helper.eyes => {
                        assert!((r.rect.height() - 0.36 * 18.).abs() < 0.01);
                        helper_eyes += 1;
                    }
                    Shape::Rect(r) if r.rect.center().x > 170. && r.fill == p.helper.body => helper += 1,
                    Shape::Rect(r) if r.fill == p.logo => solid += 1,
                    Shape::Rect(r) if r.fill == p.logo_eyes && r.rect.center().x < 80. => eyes += 1,
                    Shape::Path(path) if p.glass => assert_ne!(path.fill, p.logo),
                    _ => {}
                }
            }
            assert_eq!((glass, solid), if p.glass { (3, 0) } else { (0, 2) }, "{theme}");
            assert_eq!((eyes, helper_eyes), (2, 2), "{theme}");
            assert_eq!(helper, usize::from(!p.glass), "{theme}");
        }
    }

    #[test]
    fn glass_helper_uses_wall_ink_unless_overridden_and_restores_solid_color() {
        let mut cfg = crate::store::Config::default();
        cfg.set_color(2, "c088ee".into());
        for theme in ["glass_dark", "glass_light"] {
            for mode in [0, 1, 2] {
                cfg.helper_eyes = mode;
                let p = crate::w::configured(theme, &cfg);
                assert_eq!(p.helper.eyes, [p.logo_eyes, Color32::BLACK, Color32::WHITE][mode]);
                assert_ne!(p.helper.body, HELPER_YELLOW);
                assert_eq!(crate::w::configured("dark", &cfg).helper.body, Color32::from_rgb(192, 136, 238));
            }
        }
    }

    #[test]
    fn old_settings_keep_yellow_helper_and_auto_contrast() {
        let cfg: crate::store::Config = serde_json::from_str("{}").unwrap();
        let style = crate::w::configured("OLED", &cfg).helper;
        assert_eq!(style.body, HELPER_YELLOW);
        assert_eq!(style.eyes, Color32::BLACK);
        assert_eq!(HelperStyle::new("120030", 0).eyes, Color32::WHITE);
        assert_eq!(HelperStyle::new("bad", 0).body, HELPER_YELLOW);
    }

    #[test]
    fn custom_helper_survives_reload_independently_of_theme() {
        let mut cfg = crate::store::Config::default();
        cfg.set_color(2, "2368a1".into());
        cfg.helper_eyes = 1;
        let saved = serde_json::to_string(&cfg).unwrap();
        let cfg: crate::store::Config = serde_json::from_str(&saved).unwrap();
        assert_eq!(cfg.color(2), "2368a1");
        assert!(cfg.logo_color.is_empty() && cfg.accent.is_empty());
        for theme in ["OLED", "light", "dark"] {
            let style = crate::w::configured(theme, &cfg).helper;
            assert_eq!(style.body, Color32::from_rgb(35, 104, 161));
            assert_eq!(style.eyes, Color32::BLACK);
        }
        assert_eq!(HelperStyle::new("", 2).eyes, Color32::WHITE);
    }
}

#[cfg(test)]
mod continuity_tests {
    use super::*;

    fn input(now: f64, size: f32) -> Inp {
        Inp {
            now, size, c: pos2(16. + size / 2., 12. + size / 2.),
            ptr: Some(pos2(550., 30.)), hovered: false, clicked: false, down: false,
            focused: true, busy: true, ppp: 1., seed: 33,
            win: Rect::from_min_size(Pos2::ZERO, vec2(1200., 800.)),
        }
    }

    fn initial() -> State {
        let i = input(1., 38.);
        State {
            init: true, frame: 1, last_now: i.now, prev_ptr: i.ptr,
            anchor: i.ptr.unwrap(), rng: 33, mode: Mode::Watch,
            ..Default::default()
        }
    }

    #[test]
    fn header_change_keeps_independent_gestures() {
        let mut dance = initial();
        let mut heart = initial();
        let mut plane = initial();
        dance.dn = true;
        heart.heart_start(&input(1., 38.));
        plane.plane_start(&input(1., 38.), false);
        for (frame, time, size) in [(6, 1.2, 32.), (10, 1.4, 38.)] {
            let i = input(time, size);
            dance.think(&i, frame, false);
            heart.think(&i, frame, false);
            plane.think(&i, frame, false);
            assert!(dance.dn && dance.dn_t >= 0.19);
            assert!(heart.ht && !heart.ht_caught && heart.ht_t >= 0.19);
            assert!(plane.pl && plane.pl_t >= 0.19);
        }
        let mut touch = input(1.45, 38.);
        touch.hovered = true;
        touch.ptr = Some(touch.c);
        for (frame, time, hover) in [(11, 1.45, true), (12, 1.49, false), (13, 1.53, true)] {
            touch.now = time;
            touch.hovered = hover;
            touch.ptr = if hover { Some(touch.c) } else { Some(pos2(550., 30.)) };
            dance.think(&touch, frame, false);
            heart.think(&touch, frame, false);
            plane.think(&touch, frame, false);
            assert!(dance.dn && heart.ht && !heart.ht_caught && plane.pl);
            assert!((dance.dn_t - (time-1.) as f32).abs()<0.001);
            assert!((heart.ht_t - (time-1.) as f32).abs()<0.001);
            assert!((plane.pl_t - (time-1.) as f32).abs()<0.001);
        }
        touch.now = 1.57;
        touch.clicked = true;
        dance.think(&touch, 14, false);
        heart.think(&touch, 14, false);
        plane.think(&touch, 14, false);
        assert!(!dance.dn && heart.ht_caught && !plane.pl);
    }

    #[test]
    fn approaching_pointer_does_not_cancel_plane_or_restart_sleep() {
        let mut plane=initial();
        plane.plane_start(&input(1.,38.),false);
        let mut sleeping=initial();
        sleeping.mode=Mode::Asleep;
        sleeping.still_t=ASLEEP_AT+10.;
        for n in 2..12 {
            let mut i=input(1.+n as f64/60.,38.);
            i.hovered=n>8;
            i.ptr=Some(i.c+vec2((11-n) as f32*8.,0.));
            plane.think(&i,n,false);
            assert!(plane.pl);
            if i.hovered {sleeping.think(&i, n-7,false);assert!(sleeping.mode==Mode::Asleep);}
        }
    }

    #[test]
    fn real_job_keeps_focused_logo_awake_without_a_dance_or_plane() {
        let mut s = initial();
        s.still_t = ASLEEP_AT + 2.;
        s.mode = Mode::Asleep;
        s.job_active = true;
        for frame in 2..12 {
            s.think(&input(frame as f64, 32.), frame, false);
            assert!(s.mode == Mode::Watch && !s.pl && !s.dn && !s.ht);
        }
        s.job_active = false;
        s.think(&input(12.,32.),12,false);
        assert!(s.mode == Mode::Asleep);
    }

    #[test]
    fn sleeping_logo_keeps_moving_after_focus_loss() {
        let ctx = egui::Context::default();
        let p = crate::w::palette("OLED");
        let mut s = initial();
        s.still_t = ASLEEP_AT + 1.;
        s.mode = Mode::Asleep;
        s.prev_ptr = None;
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("fastik_main_state"),s));
        let mut heights = Vec::new();
        for n in 0..510 {
            let time = 1. + n as f64 / 60.;
            let input = egui::RawInput { time:Some(time), focused:n<180, ..Default::default() };
            let mut out = ctx.run_ui(input,|ui| active_logo(ui,&p,32.,time,(200..450).contains(&n),None));
            out.textures_delta.clear();
            if n<190 {continue;}
            let state=ctx.data_mut(|d| d.get_temp::<State>(egui::Id::unique("fastik_main_state"))).unwrap();
            assert!(state.mode==Mode::Asleep && state.activity.sleeping() && state.pose.shut>0.95,"sleep lost on frame {n}");
            assert!(out.viewport_output[&egui::ViewportId::ROOT].repaint_delay<=Duration::from_millis(17));
            let y = out.shapes.iter().find_map(|s| match &s.shape {
                Shape::Rect(r) if r.fill==Color32::from_rgb(118,190,255) => {
                    assert_eq!(r.round_to_pixels,Some(false));
                    Some(r.rect.center().y)
                }
                _=>None,
            }).expect("missing blanket");
            heights.push(y);
        }
        assert!(heights.windows(2).all(|pair| (pair[1]-pair[0]).abs()<0.05));
        assert!(heights.windows(2).filter(|pair| pair[0]!=pair[1]).count()>300);
    }

    #[test]
    fn blanket_settles_without_waking_or_restarting() {
        let mut s = initial();
        s.still_t = ASLEEP_AT + 1.;
        for n in 1..=150 {
            let i = input(1. + n as f64 / 30., if n < 34 { 38. } else { 32. });
            s.think(&i, n + 1, false);
            s.activity.step(i.now, false, None, true, true, s.still_t, 33, s.mode == Mode::Asleep, true);
            assert!(s.mode == Mode::Asleep && s.activity.sleeping(), "frame {n}");
        }
        assert!(!s.activity.playing());
        let mut i = input(6.1, 32.);
        i.ptr = Some(pos2(650., 300.));
        s.think(&i, 152, false);
        assert!(s.mode != Mode::Asleep);
    }
}
