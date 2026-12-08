//! Главное окно: стримеры слева, вкладки с плавными переходами, список клипов, записи, YouTube, настройки.
use crate::editor_ui::EditorUi;
use crate::engine::{Engine, Event};
use crate::extra::{self, YtVideo};
use crate::store::{self, BaseRow, Clip, Shared, Store, Streamer};
use crate::twitch::{self, Vod};
use crate::w::{self, Kind, Pal};
use crossbeam_channel::Receiver;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Key, Rect, Sense, Stroke, StrokeKind, Ui};
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Вкладка, к которой относится список клипов: 0 и 1 — стримы, 2 — фильмы, 3 — YouTube.
fn mode_home(mode: usize) -> &'static str {
    match mode {
        2 => "Фильмы",
        3 => "YouTube",
        _ => "Клипы",
    }
}

pub const TABS: &[&str] = &["Клипы", "Редактор", "Записи", "YouTube", "Фильмы", "Настройки"];
const PAGES: &[&str] = &["Настройки", "База стримеров", "Журнал"];
const KINDS: &[&str] = &["Обычные", "Отредактированные", "Все вместе"];
const TRANS: f64 = 0.34;

pub const SCALE_TEXT: &str = "75 и выше: Огонь. 55–74: Хороший. 35–54: Средний. Ниже 35: Слабый.\n\nСвои моменты (эфир, записи, YouTube):\n  • чат резко ускорился: до 40 баллов\n  • в чате смайлики 7TV, смех, «))», капс: до 20\n  • звук громче обычного (крик, смех): до 25\n  • чат и звук сработали вместе: ещё 15\nЕсли чата нет, момент оценивается только по звуку и получает не больше 75.\n\nГотовые клипы зрителей:\n  • просмотры: до 40 баллов\n  • скорость набора просмотров: до 15\n  • длина 12–45 секунд: до 15\n  • перепад громкости внутри клипа: до 20\n  • зритель дал клипу своё название: 10";

#[derive(Clone, Copy, PartialEq)]
enum Col {
    Score,
    Login,
    Source,
    Title,
    Dur,
    Created,
}

#[derive(Default)]
struct ClipList {
    sel: HashSet<String>,
    anchor: Option<String>,
}

pub struct App {
    pub store: Shared,
    pub eng: Engine,
    rx: Receiver<Event>,
    pub pal: Pal,
    theme: String,
    tab: usize,
    tab_from: usize,
    tab_t0: f64,
    page: usize,
    page_from: usize,
    page_t0: f64,
    status: String,
    progress: f32,
    busy: bool,
    logs: Vec<String>,
    add_text: String,
    kind: usize,
    search: String,
    sort: Option<(Col, bool)>,
    lists: [ClipList; 4],
    yt_view: usize,
    confirm_delete: Option<Vec<String>>,
    vod_login: String,
    vods: Vec<Vod>,
    vod_sel: Option<String>,
    vod_url: String,
    yt_text: String,
    movie_text: String,
    /// Ссылка на готовый клип Twitch, который надо добавить в список.
    clip_link: String,
    /// Новая версия из GitHub, если она вышла.
    update: Option<crate::update::Release>,
    /// 0 — ничего, 1 — качается, 2 — поставлена, ждёт перезапуска.
    update_state: u8,
    yt_rows: Vec<YtVideo>,
    yt_sel: Option<String>,
    chat_pick: Option<(egui::TextureHandle, [f32; 4], Option<egui::Pos2>)>,
    base: Vec<BaseRow>,
    base_sel: Option<String>,
    token_input: String,
    token_state: (String, bool),
    pub editor: EditorUi,
    t_start: std::time::Instant,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        let st = Store::load();
        let theme = st.cfg.theme.clone();
        let store: Shared = Arc::new(Mutex::new(st));
        let (tx, rx) = crossbeam_channel::unbounded();
        let eng = Engine::new(store.clone(), tx);
        eng.sync_watchers();
        eng.status_poller();
        // ffmpeg и yt-dlp программа ставит себе сама при первом запуске, руками ничего ставить не нужно
        {
            let e = eng.clone();
            std::thread::spawn(move || {
                let say = |t: String| e.emit(Event::Say(t));
                if crate::ff::ffmpeg().is_none() {
                    if let Err(err) = crate::ff::ensure_ffmpeg(&say) {
                        say(err);
                        return;
                    }
                    say("ffmpeg установлен, можно работать".into());
                }
                if !extra::ytdlp_path().is_file() {
                    let _ = extra::ensure_ytdlp(&say);
                }
            });
        }
        w::setup_fonts(&cc.egui_ctx);
        let pal = w::palette(&theme);
        w::apply_style(&cc.egui_ctx, &pal);
        let first = store.lock().unwrap().cfg.streamers.first().map(|s| s.login.clone()).unwrap_or_default();
        let has_token = !store.lock().unwrap().cfg.token.is_empty();
        let editor = EditorUi::new(store.clone(), eng.clone());
        let mut app = Self {
            store,
            eng,
            rx,
            pal,
            theme,
            tab: 0,
            tab_from: 0,
            tab_t0: -10.0,
            page: 0,
            page_from: 0,
            page_t0: -10.0,
            status: "Добавь стримера слева, и приложение начнёт следить за эфиром.".into(),
            progress: 0.0,
            busy: false,
            logs: vec![],
            add_text: String::new(),
            kind: 0,
            search: String::new(),
            sort: None,
            lists: Default::default(),
            confirm_delete: None,
            vod_login: first,
            vods: vec![],
            vod_sel: None,
            vod_url: String::new(),
            yt_text: String::new(),
            yt_view: 0,
            movie_text: String::new(),
            clip_link: String::new(),
            update: None,
            update_state: 0,
            yt_rows: vec![],
            yt_sel: None,
            chat_pick: None,
            base: store::load_base(),
            base_sel: None,
            token_input: String::new(),
            token_state: (String::new(), has_token),
            editor,
            t_start: std::time::Instant::now(),
        };
        app.token_state.0 = app.token_text();
        // обновления проверяются один раз при запуске, в фоне; в режиме самопроверки сеть не трогаем
        if std::env::var("FC_TEST").is_err() {
            let tx = app.eng.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Event::Update(crate::update::check()));
            });
        }
        app
    }

    fn say(&mut self, t: impl Into<String>) {
        self.status = t.into();
    }

    fn cfg<R>(&self, f: impl FnOnce(&store::Config) -> R) -> R {
        f(&self.store.lock().unwrap().cfg)
    }

    fn set_cfg(&self, f: impl FnOnce(&mut store::Config)) {
        let mut s = self.store.lock().unwrap();
        f(&mut s.cfg);
        s.save();
    }

    pub fn go_tab(&mut self, i: usize, now: f64) {
        if i != self.tab {
            if TABS[self.tab] == "Редактор" {
                self.editor.leave();
            }
            self.tab_from = self.tab;
            self.tab = i;
            self.tab_t0 = now;
        }
    }

    fn token_text(&self) -> String {
        let (t, login) = self.cfg(|c| (c.token.clone(), c.token_login.clone()));
        if !t.is_empty() {
            format!("Подключён аккаунт {login}. Когда в эфире находится момент, клип создаётся и на Twitch от этого аккаунта.")
        } else {
            "Аккаунт не подключён. Токен вставляй только сюда. Он хранится на этом компьютере и нужен, чтобы создавать клипы на Twitch от твоего имени во время эфира.".into()
        }
    }

    // ---------- события ----------

    fn events(&mut self, now: f64) {
        while let Ok(e) = self.rx.try_recv() {
            match e {
                Event::Say(t) => self.say(t),
                Event::Log(t) => {
                    self.logs.push(t);
                    if self.logs.len() > 500 {
                        self.logs.drain(..self.logs.len() - 500);
                    }
                }
                Event::Progress(t, v) => {
                    self.status = t;
                    self.progress = v;
                }
                Event::Busy(b) => {
                    self.busy = b;
                    if !b && self.progress >= 0.999 {
                        self.progress = 0.0;
                    }
                }
                Event::Clips | Event::Status => {}
                Event::Base => self.base = store::load_base(),
                Event::LiveFound(rows) => {
                    let have: HashSet<String> = self.cfg(|c| c.streamers.iter().map(|s| s.login.clone()).collect());
                    let new: Vec<_> = rows.into_iter().filter(|r| !have.contains(&r.login)).collect();
                    self.set_cfg(|c| {
                        for r in &new {
                            c.streamers.push(Streamer { login: r.login.clone(), id: r.id.clone(), name: r.name.clone(), watch: true });
                        }
                    });
                    self.eng.sync_watchers();
                    let names: Vec<String> = new.iter().take(8).map(|r| r.name.clone()).collect();
                    self.say(if new.is_empty() { "Из базы сейчас никто не в эфире или все уже в списке.".into() } else { format!("Добавил стримеров в эфире: {}. {}", new.len(), names.join(", ")) });
                }
                Event::Vods(login, r) => match r {
                    Ok(v) => {
                        self.say(format!("{login}: записей {}.", v.len()));
                        if v.is_empty() {
                            self.say(format!("{login}: сохранённых записей нет. Поищи перезаливы на вкладке «YouTube»."));
                        }
                        self.vods = v;
                    }
                    Err(e) => self.say(format!("Записи не загрузились: {e}")),
                },
                Event::Added(r, _) => match r {
                    Err(e) => self.say(e),
                    Ok(u) => {
                        self.set_cfg(|c| c.streamers.push(Streamer { login: u.login.clone(), id: u.id.clone(), name: u.name.clone(), watch: true }));
                        self.add_text.clear();
                        self.eng.sync_watchers();
                        self.say(format!("{} добавлен. Слежу за эфиром.", u.name));
                    }
                },
                Event::YtFound(r) => match r {
                    Ok(v) => {
                        self.say(format!("Нашёл роликов: {}. Выбери и нажми «Найти моменты».", v.len()));
                        self.yt_rows = v;
                    }
                    Err(e) => self.say(format!("Поиск не получился: {e}")),
                },
                Event::YtFrame(r) => match r {
                    Ok((p, _)) => match image::open(&p) {
                        Ok(img) => {
                            let img = img.to_rgb8();
                            let ci = egui::ColorImage::from_rgb([img.width() as usize, img.height() as usize], img.as_raw());
                            let tex = self.editor.ctx().load_texture("chatpick", ci, egui::TextureOptions::LINEAR);
                            let r = self.cfg(|c| c.yt_chat_rect).unwrap_or([0.72, 0.1, 1.0, 0.9]);
                            self.chat_pick = Some((tex, r, None));
                            self.say("Выдели чат на кадре.");
                        }
                        Err(e) => self.say(format!("Кадр не открылся: {e}")),
                    },
                    Err(e) => self.say(format!("Кадр не получился: {e}")),
                },
                Event::Update(r) => {
                    if let Ok(Some(rel)) = r {
                        self.say(format!("Вышла версия {}. Кнопка «Обновить» слева, под названием программы.", rel.version));
                        self.update = Some(rel);
                    }
                }
                Event::Updated(r) => match r {
                    Ok(()) => {
                        self.update_state = 2;
                        self.say("Новая версия поставлена. Нажми «Перезапустить», чтобы открыть её.");
                    }
                    Err(e) => {
                        self.update_state = 0;
                        self.say(format!("Обновление не поставилось: {e}"));
                    }
                },
                Event::Token(r) => {
                    self.token_state = match r {
                        Err(e) => (format!("Twitch не ответил: {e}"), false),
                        Ok(None) => ("Twitch не принял этот токен. Проверь, что он скопирован целиком и не истёк.".into(), false),
                        Ok(Some(i)) if !i.scopes.is_empty() && !i.scopes.iter().any(|s| s == "clips:edit") => {
                            ("У токена нет права clips:edit. Создай токен с этим правом и вставь его снова.".into(), false)
                        }
                        Ok(Some(i)) => {
                            self.set_cfg(|c| {
                                c.token = i.token.clone();
                                c.token_login = i.login.clone();
                                c.token_client = i.client_id.clone();
                            });
                            self.token_input.clear();
                            (self.token_text(), true)
                        }
                    }
                }
                ev @ (Event::Stock(_) | Event::Subs(..) | Event::SubsStep(_) | Event::Edited(_)) => {
                    if let Some(msg) = self.editor.event(ev) {
                        self.say(msg);
                    }
                    if self.editor.saved_now {
                        self.editor.saved_now = false;
                        self.kind = 1;
                    }
                }
            }
        }
        let _ = now;
    }

    // ---------- окно ----------

    pub fn frame(&mut self, ui: &mut Ui) {
        let now = self.t_start.elapsed().as_secs_f64();
        self.events(now);
        let p = self.pal;
        self.sidebar(ui, &p, now);
        self.statusbar(ui, &p);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 14, right: 16, top: 12, bottom: 6 })).show(ui, |ui| {
            // вкладки: плашка выбранной плавно едет
            ui.horizontal(|ui| {
                let avail = ui.available_width();
                let mut t = self.tab;
                let tw: f32 = 6.0 + TABS.iter().map(|x| ui.painter().layout_no_wrap(w::with_icon(x), w::fb(13.0), p.text).size().x + 24.0).sum::<f32>();
                ui.add_space(((avail - tw) / 2.0).max(0.0));
                if w::seg(ui, &p, "tabs", TABS, &mut t) {
                    self.go_tab(t, now);
                }
            });
            ui.add_space(8.0);
            let rect = ui.available_rect_before_wrap();
            ui.painter().rect_filled(rect, CornerRadius::same(16), p.card);
            ui.painter().rect_stroke(rect, CornerRadius::same(16), Stroke::new(1.0, p.border), StrokeKind::Inside);
            let k = ((now - self.tab_t0) / TRANS).clamp(0.0, 1.0) as f32;
            let e = w::ease_out(k);
            let dir = if self.tab >= self.tab_from { 1.0 } else { -1.0 };
            let inner = rect.shrink2(vec2(14.0, 12.0));
            let shifted = inner.translate(vec2(dir * (1.0 - e) * 46.0, 0.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(shifted).id_salt(("tab", self.tab)).layout(egui::Layout::top_down(egui::Align::Min)));
            child.set_clip_rect(rect.shrink(1.0));
            child.multiply_opacity(e.max(0.02));
            match TABS[self.tab] {
                "Клипы" => self.tab_clips(&mut child, &p, now, 0),
                "Редактор" => self.editor.show(&mut child, &p),
                "Записи" => self.tab_vods(&mut child, &p),
                "YouTube" => self.tab_youtube(&mut child, &p, now),
                "Фильмы" => self.tab_movies(&mut child, &p, now),
                _ => self.tab_settings(&mut child, &p, now),
            }
            ui.allocate_rect(rect, Sense::hover());
            if k < 1.0 {
                ui.ctx().request_repaint();
            }
        });
        self.modals(ui, &p);
        if self.editor.want_editor {
            self.editor.want_editor = false;
            self.go_tab(1, now);
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(if self.busy { 100 } else { 400 }));
    }

    fn statusbar(&mut self, ui: &mut Ui, p: &Pal) {
        egui::Panel::bottom("status").frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 18, right: 18, top: 4, bottom: 10 })).show_separator_line(false).show(ui, |ui| {
            ui.horizontal(|ui| {
                let busy = self.busy || (self.progress > 0.001 && self.progress < 0.999);
                let t = ui.ctx().animate_bool_with_time(Id::unique("busy"), busy, 0.25);
                let right = if t > 0.01 { 360.0 * t } else { 0.0 };
                let wv = (ui.available_width() - right).max(100.0);
                ui.add_sized([wv, 22.0], egui::Label::new(egui::RichText::new(&self.status).font(w::f(12.5)).color(p.muted)).truncate());
                if t > 0.01 {
                    ui.multiply_opacity(t);
                    ui.label(egui::RichText::new(format!("идёт работа · {:.0}%", self.progress * 100.0)).font(w::f(12.0)).color(p.muted));
                    let (r, _) = ui.allocate_exact_size(vec2(140.0, 22.0), Sense::hover());
                    let bar = Rect::from_center_size(r.center(), vec2(140.0, 6.0));
                    ui.painter().rect_filled(bar, CornerRadius::same(3), p.soft);
                    let shown = ui.ctx().animate_value_with_time(Id::unique("prog"), self.progress, 0.3);
                    ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * shown.clamp(0.0, 1.0), 6.0)), CornerRadius::same(3), p.accent);
                    if self.busy && w::button(ui, p, "Стоп", Kind::Danger).clicked() {
                        self.eng.cancel();
                    }
                }
            });
        });
    }

    // ---------- левая панель ----------

    fn sidebar(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        let hide = TABS[self.tab] == "Редактор";
        let k = w::ease_out(ui.ctx().animate_bool_with_time(Id::unique("side_hide"), hide, 0.3));
        let width = 300.0 * (1.0 - k);
        if width < 1.0 {
            return;
        }
        egui::Panel::left("side").exact_size(width).resizable(false).show_separator_line(false).frame(egui::Frame::new().fill(p.side)).show(ui, |ui| {
            // содержимое не сжимается, а уезжает влево вместе с краем панели
            let full = ui.max_rect();
            let inner = Rect::from_min_size(pos2(full.right() - 300.0 + 16.0, full.top() + 16.0), vec2(268.0, full.height() - 32.0));
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
            ui.set_clip_rect(full);
            let ui = &mut ui;
            ui.horizontal(|ui| {
                logo(ui, p, 38.0, now);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    w::title(ui, p, "FastClipper", 18.0);
                    ui.label(egui::RichText::new("Удобно · Просто · Быстро").font(w::f(12.5)).color(p.muted));
                });
            });
            ui.add_space(8.0);
            if w::button_sized(ui, p, "Telegram-канал @Fast_Clipper", Kind::Soft, 268.0).on_hover_text("Новости и обновления FastClipper: t.me/Fast_Clipper").clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(TG_CHANNEL));
            }
            // обновление из GitHub: кнопка появляется, только когда вышла версия новее
            if let Some(rel) = self.update.clone() {
                ui.add_space(6.0);
                match self.update_state {
                    0 => {
                        if w::button_sized(ui, p, &format!("Обновить до {}", rel.version), Kind::Accent, 268.0).on_hover_text(format!("Сейчас стоит {}. Новая версия скачается с GitHub и встанет на место этой.", crate::update::VERSION)).clicked() {
                            self.update_state = 1;
                            self.say(format!("Скачиваю версию {}…", rel.version));
                            let tx = self.eng.tx.clone();
                            std::thread::spawn(move || {
                                let _ = tx.send(Event::Updated(crate::update::install(&rel, |_| {})));
                            });
                        }
                    }
                    1 => {
                        ui.label(egui::RichText::new(format!("Скачиваю версию {}…", rel.version)).font(w::f(12.5)).color(p.muted));
                    }
                    _ => {
                        if w::button_sized(ui, p, "Перезапустить", Kind::Accent, 268.0).on_hover_text("Закрыть программу и открыть новую версию").clicked() {
                            // как при обычном выходе: остановить слежение и запись, сохранить настройки
                            self.eng.stop_all();
                            self.editor.leave();
                            self.store.lock().unwrap().save();
                            std::thread::sleep(std::time::Duration::from_millis(1500));
                            crate::update::restart();
                        }
                    }
                }
            }
            ui.add_space(14.0);
            ui.label(egui::RichText::new("Стримеры").font(w::fb(13.5)).color(p.muted));
            ui.horizontal(|ui| {
                let r = w::input(ui, p, &mut self.add_text, "ник или ссылка на канал", ui.available_width() - 104.0);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if w::button_sized(ui, p, "Добавить", Kind::Accent, 96.0).clicked() || enter {
                    self.add_streamer(None);
                }
            });
            ui.add_space(6.0);
            let bottom_h = 86.0;
            let h = ui.available_height() - bottom_h;
            egui::ScrollArea::vertical().id_salt("streamers").max_height(h).auto_shrink([false, false]).show(ui, |ui| {
                self.streamer_cards(ui, p);
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let half = (ui.available_width() - 8.0) / 2.0;
                if w::button_sized(ui, p, "Выбрать все", Kind::Soft, half).clicked() {
                    self.watch_all(true);
                }
                if w::button_sized(ui, p, "Очистить все", Kind::Soft, half).clicked() {
                    self.watch_all(false);
                }
            });
            if w::button_sized(ui, p, "Добавить стримеров в онлайне", Kind::Accent, ui.available_width()).clicked() {
                self.say("Смотрю, кто из базы сейчас в эфире…");
                let have = self.cfg(|c| c.streamers.iter().map(|s| s.login.clone()).collect());
                self.eng.add_live(have);
            }
        });
    }

    fn streamer_cards(&mut self, ui: &mut Ui, p: &Pal) {
        let streamers = self.cfg(|c| c.streamers.clone());
        if streamers.is_empty() {
            w::wrap(ui, p, "Пока никого нет. Впиши ник стримера выше или возьми из базы стримеров в настройках.", 12.5, true);
            return;
        }
        let status = self.eng.status.lock().unwrap().clone();
        let mut remove = None;
        let mut toggle = None;
        for s in &streamers {
            let st = status.get(&s.login);
            let fill = if p.side == p.card { p.field } else { p.card };
            egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, p.border)).corner_radius(12).inner_margin(egui::Margin { left: 12, right: 10, top: 10, bottom: 10 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let live = st.is_some_and(|x| x.live);
                    let (r, _) = ui.allocate_exact_size(vec2(12.0, 18.0), Sense::hover());
                    if live {
                        let t = (ui.input(|i| i.time) * 2.2).sin() as f32 * 0.5 + 0.5;
                        ui.painter().circle_filled(r.center(), 4.0 + 3.0 * t, p.live.gamma_multiply(0.25 * (1.0 - t)));
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
                    }
                    w::dot(ui, r.center(), 4.5, if live { p.live } else { p.idle });
                    ui.label(egui::RichText::new(if s.name.is_empty() { &s.login } else { &s.name }).font(w::fb(14.5)).color(p.text));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // ✕ живёт в шапке карточки рядом с переключателем: в нижнем ряду он наезжал на «Записи»
                        if w::button_sized(ui, p, "✕", Kind::Ghost, 28.0).on_hover_text("Убрать из списка").clicked() {
                            remove = Some(s.login.clone());
                        }
                        let mut on = s.watch;
                        if w::toggle(ui, p, &mut on).changed() {
                            toggle = Some((s.login.clone(), on));
                        }
                    });
                });
                let sub = if !s.watch {
                    match st {
                        Some(x) if x.live => format!("в эфире · {} зрителей · не слежу", x.viewers),
                        Some(_) => "не в эфире · не слежу".to_string(),
                        None => "проверяю…".to_string(),
                    }
                } else if let Some(x) = st.filter(|x| x.live) {
                    format!("{} · {} зрителей", if x.rec { "слежу за эфиром" } else { "в эфире, подключаюсь" }, x.viewers)
                } else if st.is_some() {
                    "не в эфире, жду начала".into()
                } else {
                    "проверяю…".into()
                };
                ui.label(egui::RichText::new(sub).font(w::f(12.0)).color(p.muted));
                ui.horizontal(|ui| {
                    // две кнопки делят ширину карточки поровну и не вылезают за край при узкой панели
                    let half = ((ui.available_width() - ui.spacing().item_spacing.x) / 2.0).max(60.0);
                    if w::button_sized(ui, p, "Клипы", Kind::Soft, half).on_hover_text("Клипы зрителей").clicked() {
                        self.say(format!("{}: собираю клипы зрителей…", s.login));
                        self.eng.fetch_ready(vec![s.login.clone()]);
                    }
                    if w::button_sized(ui, p, "Записи", Kind::Soft, half).on_hover_text("Записи стримов").clicked() {
                        self.vod_login = s.login.clone();
                        let now = self.t_start.elapsed().as_secs_f64();
                        self.go_tab(2, now);
                        self.load_vods();
                    }
                });
            });
            ui.add_space(6.0);
        }
        if let Some((l, on)) = toggle {
            self.set_cfg(|c| {
                if let Some(s) = c.streamers.iter_mut().find(|s| s.login == l) {
                    s.watch = on;
                }
            });
            self.eng.sync_watchers();
        }
        if let Some(l) = remove {
            self.set_cfg(|c| c.streamers.retain(|s| s.login != l));
            self.eng.sync_watchers();
        }
    }

    fn add_streamer(&mut self, login: Option<String>) {
        let Some(login) = login.or_else(|| twitch::parse_login(&self.add_text)) else {
            self.say("Впиши ник латиницей или ссылку вида twitch.tv/ник.");
            return;
        };
        if self.cfg(|c| c.streamers.iter().any(|s| s.login == login)) {
            self.say(format!("{login} уже в списке."));
            return;
        }
        self.say(format!("Ищу {login} на Twitch…"));
        let tx = self.eng.tx.clone();
        std::thread::spawn(move || {
            let r = match twitch::user_info(&login) {
                Ok(Some(u)) => Ok(u),
                Ok(None) => Err(format!("Канал {login} на Twitch не найден.")),
                Err(e) => Err(format!("Twitch не ответил: {e}")),
            };
            let _ = tx.send(Event::Added(r, true));
        });
    }

    fn watch_all(&mut self, on: bool) {
        self.set_cfg(|c| c.streamers.iter_mut().for_each(|s| s.watch = on));
        self.eng.sync_watchers();
        self.say(if on { "Слежение включено у всех." } else { "Слежение выключено у всех." });
    }

    // ---------- клипы ----------

    /// mode: 0 — клипы со стримов, 1 — пойманные в эфире, 2 — из фильмов (во вкладке «Фильмы»).
    fn tab_clips(&mut self, ui: &mut Ui, p: &Pal, now: f64, mode: usize) {
        let live = mode == 1;
        let li = mode;
        if live {
            let status = self.eng.status.lock().unwrap().clone();
            let names: Vec<String> = self.cfg(|c| c.streamers.iter().filter(|s| s.watch && status.get(&s.login).is_some_and(|x| x.live)).map(|s| if s.name.is_empty() { s.login.clone() } else { s.name.clone() }).collect());
            ui.horizontal(|ui| {
                w::title(ui, p, if names.is_empty() { "Сейчас никто из списка не в эфире".to_string() } else { format!("Сейчас в эфире: {}", names.join(", ")) }, 15.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    w::label(ui, p, "Здесь только клипы, пойманные во время эфира.", 12.5, true);
                });
            });
        } else {
            ui.horizontal(|ui| {
                let mut k = self.kind;
                if w::seg(ui, p, "kind", KINDS, &mut k) {
                    self.kind = k;
                }
                ui.add_space(6.0);
                w::input(ui, p, &mut self.search, if mode >= 2 { "Поиск по названию" } else { "Поиск по каналу стримера" }, 220.0);
                if w::button_sized(ui, p, "✕", Kind::Soft, 34.0).clicked() {
                    self.search.clear();
                }
                let (n, ed) = {
                    let s = self.store.lock().unwrap();
                    let mine: Vec<&Clip> = s.clips.iter().filter(|c| c.home() == mode_home(mode)).collect();
                    (mine.len(), mine.iter().filter(|c| c.edited()).count())
                };
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    w::label(ui, p, format!("обычных {} · отредактированных {ed}", n - ed), 12.5, true);
                });
            });
        }
        if mode == 0 {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let r = w::input(ui, p, &mut self.clip_link, "ссылка на готовый клип Twitch: twitch.tv/ник/clip/… или clips.twitch.tv/…", ui.available_width() - 190.0);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if w::button_sized(ui, p, "Добавить клип", Kind::Accent, 170.0).on_hover_text("Скачать этот клип и положить в список, потом его можно открыть в редакторе").clicked() || enter {
                    let text = self.clip_link.trim().to_string();
                    match crate::twitch::parse_clip_slug(&text) {
                        _ if text.is_empty() => self.say("Вставь ссылку на клип Twitch в поле слева и нажми «Добавить клип»."),
                        Some(slug) if !self.eng.is_busy() => {
                            self.eng.add_twitch_clip(slug);
                            self.clip_link.clear();
                            self.say("Скачиваю клип. Он появится в этом списке, потом выдели его и нажми «Редактор».");
                        }
                        Some(_) => self.say("Сейчас идёт другая работа. Дождись её конца или останови, потом добавь клип."),
                        None => self.say("Это не похоже на ссылку клипа Twitch. Нужна ссылка вида twitch.tv/ник/clip/Название или clips.twitch.tv/Название."),
                    }
                }
            });
        }
        ui.add_space(6.0);
        let clips = self.visible(mode);
        let list_h = ui.available_height() - 104.0;
        self.table(ui, p, &clips, li, list_h);
        let sel: Vec<Clip> = clips.iter().filter(|c| self.lists[li].sel.contains(&c.id)).cloned().collect();
        ui.add_space(8.0);
        if sel.len() > 1 {
            ui.label(egui::RichText::new(format!("Выбрано клипов: {}. «Удалить» уберёт их все разом.", sel.len())).font(w::f(12.5)).color(p.text));
        } else {
            ui.label(egui::RichText::new("Несколько клипов сразу: Ctrl или Shift и клик, Ctrl+A.").font(w::f(12.5)).color(p.muted));
        }
        ui.add_space(6.0);
        w::line(ui, p);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let one = sel.first().cloned();
            if w::button(ui, p, "Редактор", Kind::Accent).clicked() {
                self.open_editor(one.clone(), now);
            }
            if w::button(ui, p, "Открыть", Kind::Soft).clicked() {
                if let Some(f) = one.as_ref().and_then(|c| c.file().cloned()) {
                    open_path(&f);
                } else if one.is_some() {
                    self.say("Файл клипа не найден: его удалили или переместили.");
                } else {
                    self.say("Сначала выбери клип в списке, потом жми «Открыть».");
                }
            }
            if w::button(ui, p, "В папке", Kind::Soft).clicked() {
                match one.as_ref().and_then(|c| c.file().cloned()) {
                    Some(f) => reveal(&f),
                    None => {
                        let d = self.cfg(|c| c.out_dir.clone());
                        let _ = std::fs::create_dir_all(&d);
                        open_path(&d);
                    }
                }
            }
            if w::button(ui, p, match mode { 2 => "Источник", 3 => "На YouTube", _ => "На Twitch" }, Kind::Soft).clicked() {
                match one.as_ref().filter(|c| !c.url.is_empty()) {
                    Some(c) => ui.ctx().open_url(egui::OpenUrl::new_tab(&c.url)),
                    None if one.is_some() && mode == 2 => self.say("Этот клип вырезан из файла на компьютере, ссылки у него нет."),
                    None if one.is_some() => self.say("У этого клипа нет ссылки на Twitch."),
                    None => self.say(match mode { 2 => "Сначала выбери клип в списке: кнопка откроет страницу, откуда он вырезан.", 3 => "Сначала выбери клип в списке: кнопка откроет его ролик на YouTube.", _ => "Сначала выбери клип в списке: кнопка откроет его страницу на Twitch." }),
                }
            }
            if w::button(ui, p, "Описание", Kind::Soft).clicked() {
                if let Some(c) = &one {
                    ui.ctx().copy_text(c.desc.clone());
                    self.say("Описание скопировано: название и хештеги.");
                } else {
                    self.say("Сначала выбери клип в списке: кнопка скопирует его название и хештеги.");
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::button(ui, p, "Удалить", Kind::Danger).clicked() {
                    self.ask_delete(&sel);
                }
                if w::button(ui, p, "Выбрать все", Kind::Soft).clicked() {
                    self.lists[li].sel = clips.iter().map(|c| c.id.clone()).collect();
                }
                if mode == 0 && w::button(ui, p, "Собрать клипы зрителей у всех", Kind::Soft).clicked() {
                    let logins: Vec<String> = self.cfg(|c| c.streamers.iter().map(|s| s.login.clone()).collect());
                    if logins.is_empty() {
                        self.say("Сначала добавь хотя бы одного стримера.");
                    } else {
                        self.eng.fetch_ready(logins);
                    }
                }
            });
        });
        if ui.ui_contains_pointer() && !ui.ctx().egui_wants_keyboard_input() {
            if ui.input(|i| i.modifiers.command && i.key_pressed(Key::A)) {
                self.lists[li].sel = clips.iter().map(|c| c.id.clone()).collect();
            }
            if ui.input(|i| i.key_pressed(Key::Delete)) {
                self.ask_delete(&sel);
            }
        }
    }

    pub fn visible(&self, mode: usize) -> Vec<Clip> {
        let live = mode == 1;
        let s = self.store.lock().unwrap();
        let q = self.search.trim().trim_start_matches('@').to_lowercase();
        let mut v: Vec<Clip> = s
            .clips
            .iter()
            .filter(|c| {
                if live {
                    return c.source == "Эфир";
                }
                let ok_kind = match self.kind {
                    0 => !c.edited(),
                    1 => c.edited(),
                    _ => true,
                };
                let q_ok = q.is_empty() || c.login.to_lowercase().contains(&q) || (mode >= 2 && c.title.to_lowercase().contains(&q));
                ok_kind && c.home() == mode_home(mode) && q_ok
            })
            .cloned()
            .collect();
        if let Some((col, desc)) = self.sort {
            v.sort_by(|a, b| {
                let o = match col {
                    Col::Score => a.score.cmp(&b.score),
                    Col::Login => a.login.to_lowercase().cmp(&b.login.to_lowercase()),
                    Col::Source => a.source.cmp(&b.source).then(b.score.cmp(&a.score)),
                    Col::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
                    Col::Dur => a.duration.partial_cmp(&b.duration).unwrap(),
                    Col::Created => a.created.cmp(&b.created),
                };
                if desc { o.reverse() } else { o }
            });
        }
        v
    }

    fn table(&mut self, ui: &mut Ui, p: &Pal, clips: &[Clip], li: usize, h: f32) {
        let live = li == 1;
        let full = ui.available_width();
        let cols: Vec<(Col, &str, f32)> = {
            let mut c = vec![(Col::Score, "Оценка", 150.0), (Col::Login, "Стример", 120.0)];
            if !live {
                c.push((Col::Source, "Откуда", 120.0));
            }
            c.push((Col::Title, "Что это", 0.0));
            c.push((Col::Dur, "Длина", 64.0));
            c.push((Col::Created, "Когда", 100.0));
            c
        };
        let fixed: f32 = cols.iter().map(|c| c.2).sum();
        let tw = (full - fixed - 24.0).max(140.0);
        let width = |c: &(Col, &str, f32)| if c.2 == 0.0 { tw } else { c.2 };
        let (outer, _) = ui.allocate_exact_size(vec2(full, h.max(120.0)), Sense::hover());
        ui.painter().rect_filled(outer, CornerRadius::same(12), p.field);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(outer.shrink(6.0)).layout(egui::Layout::top_down(egui::Align::Min)));
        // заголовки
        let (hr, _) = inner.allocate_exact_size(vec2(outer.width() - 12.0, 32.0), Sense::hover());
        inner.painter().rect_filled(hr, CornerRadius::same(8), p.soft);
        let mut x = hr.left() + 10.0;
        for c in &cols {
            let r = Rect::from_min_size(pos2(x, hr.top()), vec2(width(c), hr.height()));
            let resp = inner.interact(r, Id::unique(("head", li, c.1)), Sense::click());
            let arrow = match self.sort {
                Some((k, d)) if k == c.0 => if d { "  \u{e136}" } else { "  \u{e13c}" },
                _ => "",
            };
            inner.painter().text(pos2(r.left() + 4.0, r.center().y), Align2::LEFT_CENTER, format!("{}{arrow}", c.1), w::fb(12.0), if resp.hovered() { p.text } else { p.muted });
            if resp.clicked() {
                let num = matches!(c.0, Col::Score | Col::Dur | Col::Created);
                self.sort = match self.sort {
                    Some((k, d)) if k == c.0 && d == num => Some((k, !d)),
                    Some((k, _)) if k == c.0 => None,
                    _ => Some((c.0, num)),
                };
            }
            if resp.hovered() {
                inner.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            x += width(c);
        }
        if clips.is_empty() {
            inner.add_space(30.0);
            inner.vertical_centered(|ui| {
                w::label(ui, p, if live { "Клипов из эфира пока нет" } else { "Клипов пока нет" }, 14.0, true);
            });
            return;
        }
        let row_h = 42.0;
        let mods = inner.input(|i| i.modifiers);
        let mut clicked: Option<(usize, bool)> = None;
        egui::ScrollArea::vertical().id_salt(("clips", li)).auto_shrink([false, false]).show_rows(&mut inner, row_h, clips.len(), |ui, range| {
            for i in range {
                let c = &clips[i];
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                let selected = self.lists[li].sel.contains(&c.id);
                let hov = ui.ctx().animate_bool_with_time(resp.id.with("hv"), resp.hovered(), 0.12);
                let sel_t = ui.ctx().animate_bool_with_time(resp.id.with("sl"), selected, 0.15);
                let base = if i % 2 == 1 { p.stripe } else { p.field };
                let mut bg = w::lerp(base, p.soft_hover, hov * 0.8);
                bg = w::lerp(bg, p.sel, sel_t);
                ui.painter().rect_filled(r.shrink2(vec2(0.0, 1.5)), CornerRadius::same(8), bg);
                if sel_t > 0.01 {
                    let bar = Rect::from_min_size(pos2(r.left() + 1.0, r.top() + 9.0), vec2(3.0, (r.height() - 18.0) * sel_t));
                    ui.painter().rect_filled(bar, CornerRadius::same(2), p.accent);
                }
                let gc = w::grade_color(p, &c.grade);
                let mut x = r.left() + 10.0;
                for col in &cols {
                    let cw = width(col);
                    let cell = Rect::from_min_size(pos2(x, r.top()), vec2(cw - 8.0, r.height()));
                    let (text, color, font) = match col.0 {
                        Col::Score => (format!("{}  {} · {}", w::grade_icon(&c.grade), c.score, c.grade), gc, w::fb(13.5)),
                        Col::Login => (c.login.clone(), p.text, w::f(13.5)),
                        Col::Source => (c.source.clone(), p.muted, w::f(13.0)),
                        Col::Title => (c.title.clone(), p.text, w::f(13.5)),
                        Col::Dur => (fmt_len(c.duration), p.muted, w::f(13.0)),
                        Col::Created => (if c.created.len() >= 16 { format!("{}.{} {}", &c.created[8..10], &c.created[5..7], &c.created[11..16]) } else { c.created.clone() }, p.muted, w::f(12.5)),
                    };
                    let galley = ui.painter().layout(text, font, color, f32::INFINITY);
                    let painter = ui.painter().with_clip_rect(cell.intersect(ui.clip_rect()));
                    painter.galley(pos2(cell.left() + 4.0, cell.center().y - galley.size().y / 2.0), galley, color);
                    x += cw;
                }
                if resp.clicked() {
                    clicked = Some((i, false));
                }
                if resp.double_clicked() {
                    clicked = Some((i, true));
                }
            }
        });
        if let Some((i, dbl)) = clicked {
            let id = clips[i].id.clone();
            let l = &mut self.lists[li];
            if dbl {
                l.sel = [id.clone()].into();
                let now = self.t_start.elapsed().as_secs_f64();
                self.open_editor(Some(clips[i].clone()), now);
                return;
            }
            if mods.shift {
                let a = l.anchor.as_ref().and_then(|a| clips.iter().position(|c| &c.id == a)).unwrap_or(i);
                let (lo, hi) = (a.min(i), a.max(i));
                if !mods.command {
                    l.sel.clear();
                }
                for c in &clips[lo..=hi] {
                    l.sel.insert(c.id.clone());
                }
            } else if mods.command {
                if !l.sel.remove(&id) {
                    l.sel.insert(id.clone());
                }
                l.anchor = Some(id);
            } else {
                l.sel = [id.clone()].into();
                l.anchor = Some(id);
            }
        }
    }

    pub fn open_editor(&mut self, c: Option<Clip>, now: f64) {
        let Some(c) = c else {
            self.say("Выбери клип в списке.");
            return;
        };
        match self.editor.load(&c) {
            Ok(msg) => {
                if let Some(m) = msg {
                    self.say(m);
                }
                self.go_tab(1, now);
            }
            Err(e) => self.say(e),
        }
    }

    fn ask_delete(&mut self, sel: &[Clip]) {
        if sel.is_empty() {
            self.say("Сначала выбери клипы в списке. Несколько сразу: Ctrl или Shift и клик, либо «Выбрать все».");
            return;
        }
        self.confirm_delete = Some(sel.iter().map(|c| c.id.clone()).collect());
    }

    fn do_delete(&mut self, ids: Vec<String>) {
        let gone: HashSet<String> = ids.into_iter().collect();
        let n;
        {
            let mut s = self.store.lock().unwrap();
            let norm = |f: &str| f.replace('/', "\\").to_lowercase();
            let mut keep = HashSet::new();
            for c in s.clips.iter().filter(|c| !gone.contains(&c.id)) {
                for f in c.files.iter().chain(std::iter::once(&c.src)).filter(|f| !f.is_empty()) {
                    keep.insert(norm(f));
                }
            }
            for c in s.clips.iter().filter(|c| gone.contains(&c.id)) {
                for f in c.files.iter().chain(std::iter::once(&c.src)).filter(|f| !f.is_empty()) {
                    if keep.contains(&norm(f)) {
                        continue;
                    }
                    let _ = std::fs::remove_file(f);
                    let _ = std::fs::remove_file(Path::new(f).with_extension("txt"));
                }
            }
            let before = s.clips.len();
            s.clips.retain(|c| !gone.contains(&c.id));
            n = before - s.clips.len();
            s.save();
        }
        for l in self.lists.iter_mut() {
            l.sel.retain(|x| !gone.contains(x));
        }
        self.say(format!("Удалено клипов: {n}."));
    }

    fn modals(&mut self, ui: &mut Ui, p: &Pal) {
        if let Some(ids) = self.confirm_delete.clone() {
            let n = ids.len();
            let mut close = false;
            let mut go = false;
            egui::Modal::new(Id::unique("del")).frame(w::card(p).inner_margin(20)).show(ui.ctx(), |ui| {
                ui.set_width(380.0);
                w::title(ui, p, if n == 1 { "Удалить клип?" } else { "Удалить клипы?" }, 17.0);
                ui.add_space(4.0);
                w::wrap(ui, p, if n == 1 { "Клип будет удалён с диска. Вернуть его будет нельзя.".to_string() } else { format!("Выбранные клипы ({n} шт.) будут удалены с диска. Вернуть их будет нельзя.") }, 13.5, false);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if w::button(ui, p, "Удалить", Kind::Danger).clicked() {
                        go = true;
                    }
                    if w::button(ui, p, "Отмена", Kind::Soft).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        close = true;
                    }
                });
            });
            if go {
                self.confirm_delete = None;
                self.do_delete(ids);
            } else if close {
                self.confirm_delete = None;
            }
        }
        if self.chat_pick.is_some() {
            let mut done = None;
            egui::Modal::new(Id::unique("chat")).frame(w::card(p).inner_margin(18)).show(ui.ctx(), |ui| {
                let (tex, rect, drag) = self.chat_pick.as_mut().unwrap();
                w::title(ui, p, "Выдели мышью область, где идёт чат, и нажми «Сохранить».", 15.0);
                let sz = tex.size_vec2();
                let k = (860.0 / sz.x).min(480.0 / sz.y);
                let (r, resp) = ui.allocate_exact_size(sz * k, Sense::drag());
                ui.painter().image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                if let Some(pp) = resp.interact_pointer_pos() {
                    let fx = ((pp.x - r.left()) / r.width()).clamp(0.0, 1.0);
                    let fy = ((pp.y - r.top()) / r.height()).clamp(0.0, 1.0);
                    if resp.drag_started() {
                        *drag = Some(pos2(fx, fy));
                    }
                    if let Some(a) = *drag {
                        *rect = [a.x.min(fx), a.y.min(fy), a.x.max(fx), a.y.max(fy)];
                    }
                }
                if resp.drag_stopped() {
                    *drag = None;
                }
                let sel = Rect::from_min_max(pos2(r.left() + rect[0] * r.width(), r.top() + rect[1] * r.height()), pos2(r.left() + rect[2] * r.width(), r.top() + rect[3] * r.height()));
                ui.painter().rect_stroke(sel, CornerRadius::same(2), Stroke::new(2.5, p.accent), StrokeKind::Outside);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if w::button(ui, p, "Сохранить", Kind::Accent).clicked() {
                        done = Some(Some(*rect));
                    }
                    if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                        done = Some(None);
                    }
                });
            });
            if let Some(r) = done {
                self.chat_pick = None;
                if let Some(r) = r {
                    if r[2] - r[0] > 0.03 && r[3] - r[1] > 0.05 {
                        self.set_cfg(|c| {
                            c.yt_chat_rect = Some(r);
                            c.yt_chat = true;
                        });
                        self.say("Область чата сохранена. Переключатель «На записи виден чат» включён.");
                    } else {
                        self.say("Область слишком маленькая, выдели чат целиком.");
                    }
                }
            }
        }
    }

    // ---------- записи ----------

    fn load_vods(&mut self) {
        let login = self.vod_login.clone();
        if login.is_empty() {
            self.say("Сначала добавь стримера.");
            return;
        }
        self.say(format!("{login}: загружаю список записей…"));
        let tx = self.eng.tx.clone();
        std::thread::spawn(move || {
            let r = twitch::list_vods(&login, 15);
            let _ = tx.send(Event::Vods(login, r));
        });
    }

    fn tab_vods(&mut self, ui: &mut Ui, p: &Pal) {
        let logins: Vec<String> = self.cfg(|c| c.streamers.iter().map(|s| s.login.clone()).collect());
        ui.horizontal(|ui| {
            w::label(ui, p, "Стример", 14.0, false);
            egui::ComboBox::from_id_salt("vodwho").selected_text(if self.vod_login.is_empty() { "нет стримеров".to_string() } else { self.vod_login.clone() }).width(200.0).show_ui(ui, |ui| {
                for l in &logins {
                    ui.selectable_value(&mut self.vod_login, l.clone(), l);
                }
            });
            if w::button(ui, p, "Показать записи", Kind::Soft).clicked() {
                self.load_vods();
            }
        });
        ui.add_space(6.0);
        let h = ui.available_height() - 120.0;
        let rows: Vec<Vec<String>> = self.vods.iter().map(|v| vec![v.date.clone(), v.title.clone(), v.game.clone(), fmt_len(v.length as f64)]).collect();
        let ids: Vec<String> = self.vods.iter().map(|v| v.id.clone()).collect();
        simple_table(ui, p, "vods", &[("Дата", 100.0), ("Название", 0.0), ("Игра", 170.0), ("Длина", 80.0)], &rows, &ids, &mut self.vod_sel, h, "Нажми «Показать записи», чтобы увидеть записи стримера");
        ui.add_space(10.0);
        if w::button(ui, p, "Найти моменты в выбранной записи", Kind::Accent).clicked() {
            match self.vod_sel.clone() {
                Some(id) => {
                    self.say("Начинаю разбор записи…");
                    self.eng.analyze_vod(id);
                }
                None => self.say("Выбери запись в списке."),
            }
        }
        ui.horizontal(|ui| {
            w::input(ui, p, &mut self.vod_url, "или ссылка на запись: twitch.tv/videos/123456789", ui.available_width() - 200.0);
            if w::button(ui, p, "Разобрать по ссылке", Kind::Soft).clicked() {
                let re = regex::Regex::new(r"videos/(\d+)|^\s*(\d{6,})\s*$").unwrap();
                match re.captures(&self.vod_url).and_then(|m| m.get(1).or(m.get(2)).map(|x| x.as_str().to_string())) {
                    Some(id) => {
                        self.say("Начинаю разбор записи…");
                        self.eng.analyze_vod(id);
                    }
                    None => self.say("Нужна ссылка вида twitch.tv/videos/123456789."),
                }
            }
        });
        w::label(ui, p, "Если стример удалил запись или не выкладывает их, ищи перезаливы на вкладке «YouTube».", 12.5, true);
    }

    // ---------- YouTube ----------

    fn yt_target(&self) -> Option<String> {
        let t = self.yt_text.trim();
        if t.contains("youtu") {
            return Some(t.to_string());
        }
        self.yt_sel.as_ref().and_then(|id| self.yt_rows.iter().find(|v| &v.id == id)).map(|v| v.url.clone())
    }

    fn tab_youtube(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        let n = self.store.lock().unwrap().clips.iter().filter(|c| c.home() == "YouTube").count();
        let label = format!("Готовые клипы ({n})");
        let mut v = self.yt_view;
        if w::seg(ui, p, "ytview", &["Найти ролик", &label], &mut v) {
            self.yt_view = v;
        }
        ui.add_space(8.0);
        if self.yt_view == 1 {
            self.tab_clips(ui, p, now, 3);
            return;
        }
        ui.horizontal(|ui| {
            let r = w::input(ui, p, &mut self.yt_text, "ссылка на ролик YouTube или запрос, например: buster стрим запись", ui.available_width() - 110.0);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if w::button_sized(ui, p, "Найти", Kind::Accent, 100.0).clicked() || enter {
                let text = self.yt_text.trim().to_string();
                if text.is_empty() {
                    self.say("Вставь ссылку на ролик или напиши, что искать.");
                } else if text.contains("youtu") {
                    self.say("Начинаю разбор ролика с YouTube…");
                    self.yt_view = 1;
                    self.eng.analyze_youtube(text, String::new());
                } else {
                    self.say("Ищу на YouTube…");
                    let tx = self.eng.tx.clone();
                    let e2 = self.eng.clone();
                    std::thread::spawn(move || {
                        let say = move |t: String| e2.emit(Event::Say(t));
                        let r = extra::ensure_ytdlp(&say).and_then(|_| extra::yt_search(&text, 12));
                        let _ = tx.send(Event::YtFound(r));
                    });
                }
            }
        });
        ui.add_space(6.0);
        let h = ui.available_height() - 150.0;
        let rows: Vec<Vec<String>> = self.yt_rows.iter().map(|v| vec![v.title.clone(), v.channel.clone(), fmt_len(v.length as f64), human(v.views)]).collect();
        let ids: Vec<String> = self.yt_rows.iter().map(|v| v.id.clone()).collect();
        simple_table(ui, p, "yt", &[("Ролик", 0.0), ("Канал", 180.0), ("Длина", 80.0), ("Просмотры", 100.0)], &rows, &ids, &mut self.yt_sel, h, "Впиши запрос или вставь ссылку и нажми «Найти»");
        ui.add_space(10.0);
        if w::button(ui, p, "Найти моменты в выбранном ролике", Kind::Accent).clicked() {
            match self.yt_target() {
                Some(url) => {
                    self.say("Начинаю разбор ролика с YouTube…");
                    self.yt_view = 1;
                    self.eng.analyze_youtube(url, String::new());
                }
                None => self.say("Выбери ролик в списке или вставь ссылку."),
            }
        }
        ui.horizontal(|ui| {
            w::label(ui, p, "На записи виден чат с Twitch", 13.5, false);
            let mut on = self.cfg(|c| c.yt_chat);
            if w::toggle(ui, p, &mut on).changed() {
                self.set_cfg(|c| c.yt_chat = on);
            }
            if w::button(ui, p, "Показать, где чат", Kind::Soft).clicked() {
                match self.yt_target() {
                    None => self.say("Выбери ролик в списке или вставь ссылку, чтобы показать на нём, где чат."),
                    Some(url) => {
                        self.say("Беру кадр из ролика…");
                        let tx = self.eng.tx.clone();
                        std::thread::spawn(move || {
                            let out = store::tmp_dir().join("yt_frame.jpg");
                            let _ = std::fs::create_dir_all(store::tmp_dir());
                            let r = extra::yt_info(&url).and_then(|i| extra::yt_frame(&url, (i.length / 3).clamp(5, 1800), &out));
                            let _ = tx.send(Event::YtFrame(r));
                        });
                    }
                }
            }
            let set = self.cfg(|c| c.yt_chat_rect.is_some());
            w::label(ui, p, if set { "область чата задана" } else { "область чата не задана" }, 12.5, true);
        });
        w::wrap(ui, p, "Для записей, которые выложили другие нарезчики. Если нарезчик вывел чат с Twitch прямо на видео, включи переключатель и покажи, где чат: тогда моменты ищутся по скорости чата и по громкости. Без чата моменты ищутся только по громкости. При первом обращении к YouTube приложение один раз скачает yt-dlp.", 12.5, true);
    }

    // ---------- фильмы, сериалы, мультики ----------

    fn tab_movies(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        ui.horizontal(|ui| {
            let r = w::input(ui, p, &mut self.movie_text, "ссылка на серию или фильм (YouTube, VK Видео, Rutube…) или путь к файлу", ui.available_width() - 250.0);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if w::button_sized(ui, p, "Файл…", Kind::Soft, 100.0).clicked() {
                if let Some(f) = rfd::FileDialog::new().add_filter("Видео", &["mp4", "mkv", "mov", "webm", "avi", "m4v", "ts"]).pick_file() {
                    self.movie_text = f.to_string_lossy().to_string();
                }
            }
            if w::button_sized(ui, p, "Найти моменты", Kind::Accent, 130.0).clicked() || enter {
                let text = self.movie_text.trim().trim_matches('"').to_string();
                if text.is_empty() {
                    self.say("Вставь ссылку или выбери файл.");
                } else if text.starts_with("http") || std::path::Path::new(&text).exists() {
                    self.say("Начинаю разбор, это может занять несколько минут…");
                    self.eng.analyze_movie(text);
                } else {
                    self.say("Файл не найден. Вставь ссылку, начинающуюся с http, или выбери файл кнопкой «Файл…».");
                }
            }
        });
        ui.add_space(4.0);
        w::wrap(ui, p, "Моменты ищутся по всплескам звука (крики, смех, взрывы) и частым склейкам (экшн), титры пропускаются. Платные кинотеатры с защитой (Кинопоиск, Okko, ivi, Netflix) не поддерживаются. Сколько моментов брать и чувствительность — в настройках.", 12.0, true);
        ui.add_space(8.0);
        self.tab_clips(ui, p, now, 2);
    }

    // ---------- настройки ----------

    fn tab_settings(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        let mut pg = self.page;
        if w::seg(ui, p, "pages", PAGES, &mut pg) {
            self.page_from = self.page;
            self.page = pg;
            self.page_t0 = now;
        }
        ui.add_space(8.0);
        let k = ((now - self.page_t0) / TRANS).clamp(0.0, 1.0) as f32;
        let e = w::ease_out(k);
        let dir = if self.page >= self.page_from { 1.0 } else { -1.0 };
        let rect = ui.available_rect_before_wrap();
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.translate(vec2(dir * (1.0 - e) * 36.0, 0.0))).id_salt(("page", self.page)).layout(egui::Layout::top_down(egui::Align::Min)));
        child.multiply_opacity(e.max(0.02));
        match self.page {
            0 => self.page_settings(&mut child, p),
            1 => self.page_base(&mut child, p),
            _ => self.page_log(&mut child, p),
        }
        ui.allocate_rect(rect, Sense::hover());
        if k < 1.0 {
            ui.ctx().request_repaint();
        }
    }

    fn page_settings(&mut self, ui: &mut Ui, p: &Pal) {
        egui::ScrollArea::vertical().id_salt("settings").auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(ui.available_width() - 8.0);
            let mut cfg = self.cfg(|c| c.clone());
            let before = serde_json::to_string(&cfg).unwrap_or_default();
            section(ui, p, "Оформление", |ui| {
                ui.horizontal(|ui| {
                    w::label(ui, p, "Тема", 14.0, false);
                    let names = ["Светлая", "Тёмная", "OLED"];
                    let keys = ["light", "dark", "oled"];
                    let mut i = keys.iter().position(|k| *k == self.theme).unwrap_or(1);
                    if w::seg(ui, p, "theme", &names, &mut i) {
                        self.theme = keys[i].into();
                        cfg.theme = self.theme.clone();
                        self.pal = w::palette(&self.theme);
                        w::apply_style(ui.ctx(), &self.pal);
                    }
                });
            });
            section(ui, p, "Где хранить клипы", |ui| {
                for (key, title, hint) in [("out", "Все клипы", "сюда сохраняются найденные клипы"), ("ed", "Отредактированные", "сюда сохраняются клипы после редактора")] {
                    ui.horizontal(|ui| {
                        w::label(ui, p, title, 14.0, false);
                        w::label(ui, p, hint, 12.5, true);
                    });
                    ui.horizontal(|ui| {
                        let mut v = if key == "out" { cfg.out_dir.clone() } else { cfg.edited_root().to_string_lossy().to_string() };
                        ui.add_enabled(false, egui::TextEdit::singleline(&mut v).desired_width(ui.available_width() - 200.0).margin(vec2(10.0, 7.0)));
                        if w::button(ui, p, "Выбрать", Kind::Soft).clicked() {
                            if let Some(d) = rfd::FileDialog::new().set_directory(&v).pick_folder() {
                                let d = d.to_string_lossy().to_string();
                                if key == "out" { cfg.out_dir = d } else { cfg.edited_dir = d }
                            }
                        }
                        if w::button(ui, p, "Открыть", Kind::Soft).clicked() {
                            let _ = std::fs::create_dir_all(&v);
                            open_path(&v);
                        }
                    });
                    ui.add_space(4.0);
                }
            });
            section(ui, p, "Параметры клипов", |ui| {
                egui::Grid::new("clipopts").num_columns(2).spacing([18.0, 10.0]).show(ui, |ui| {
                    w::label(ui, p, "Формат", 13.5, false);
                    let mut i = ["vertical", "horizontal", "both"].iter().position(|k| *k == cfg.format).unwrap_or(0);
                    if w::seg(ui, p, "fmt", &["9:16", "16:9", "Оба"], &mut i) {
                        cfg.format = ["vertical", "horizontal", "both"][i].into();
                    }
                    ui.end_row();
                    w::label(ui, p, "Вертикаль", 13.5, false);
                    let mut i = if cfg.vertical_mode == "fill" { 0 } else { 1 };
                    if w::seg(ui, p, "vmode", &["Заполнить", "С фоном"], &mut i) {
                        cfg.vertical_mode = if i == 0 { "fill".into() } else { "fit".into() };
                    }
                    ui.end_row();
                    w::label(ui, p, "Качество видео", 13.5, false);
                    let q = [480, 720, 1080];
                    let mut i = q.iter().position(|x| *x == cfg.quality).unwrap_or(2);
                    if w::seg(ui, p, "qual", &["480", "720", "1080"], &mut i) {
                        cfg.quality = q[i];
                    }
                    ui.end_row();
                    w::label(ui, p, "Секунд до момента", 13.5, false);
                    w::slider_u32(ui, &mut cfg.pre, 10, 60, " с");
                    ui.end_row();
                    w::label(ui, p, "Секунд после момента", 13.5, false);
                    w::slider_u32(ui, &mut cfg.post, 5, 30, " с");
                    ui.end_row();
                    w::label(ui, p, "Учитывать контекст", 13.5, false);
                    w::check(ui, p, &mut cfg.context, "начинать клип с начала фразы и ждать, пока реакция стихнет").on_hover_text("Работает в записях стримов, YouTube и фильмах. Начало сдвигается назад до паузы в речи, конец — вперёд до тишины, каждое не больше чем на 8 секунд.");
                    ui.end_row();
                });
            });
            section(ui, p, "Поиск моментов", |ui| {
                egui::Grid::new("findopts").num_columns(2).spacing([18.0, 10.0]).show(ui, |ui| {
                    w::label(ui, p, "Чувствительность: 1 — явное, 5 — всё", 13.5, false);
                    w::slider_u32(ui, &mut cfg.sensitivity, 1, 5, "");
                    ui.end_row();
                    w::label(ui, p, "Сохранять с оценкой от", 13.5, false);
                    w::slider_u32(ui, &mut cfg.min_score, 0, 90, "");
                    ui.end_row();
                    w::label(ui, p, "Клипов из одной записи, не больше", 13.5, false);
                    w::slider_u32(ui, &mut cfg.vod_top, 3, 20, "");
                    ui.end_row();
                    w::label(ui, p, "Учитывать чат и 7TV", 13.5, false);
                    w::toggle(ui, p, &mut cfg.use_chat);
                    ui.end_row();
                    w::label(ui, p, "Учитывать громкость", 13.5, false);
                    w::toggle(ui, p, &mut cfg.use_audio);
                    ui.end_row();
                });
            });
            section(ui, p, "Клипы зрителей", |ui| {
                egui::Grid::new("readyopts").num_columns(2).spacing([18.0, 10.0]).show(ui, |ui| {
                    w::label(ui, p, "Самые просматриваемые", 13.5, false);
                    let mut i = if cfg.ready_period == "LAST_WEEK" { 1 } else { 0 };
                    if w::seg(ui, p, "period", &["За сутки", "За неделю"], &mut i) {
                        cfg.ready_period = if i == 1 { "LAST_WEEK".into() } else { "LAST_DAY".into() };
                    }
                    ui.end_row();
                    w::label(ui, p, "Сколько проверять", 13.5, false);
                    w::slider_u32(ui, &mut cfg.ready_top, 5, 10, "");
                    ui.end_row();
                    w::label(ui, p, "Сколько лучших оставлять", 13.5, false);
                    w::slider_u32(ui, &mut cfg.ready_keep, 1, 10, "");
                    ui.end_row();
                });
            });
            section(ui, p, "Мой аккаунт Twitch", |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.token_input).password(true).hint_text("вставь токен с правом clips:edit").desired_width(ui.available_width() - 330.0).margin(vec2(10.0, 7.0)));
                    if w::button(ui, p, "Вставить", Kind::Soft).clicked() {
                        match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                            Ok(t) => self.token_input = t.trim().to_string(),
                            Err(_) => self.token_state = ("В буфере обмена нет текста.".into(), false),
                        }
                    }
                    if w::button(ui, p, "Подключить", Kind::Accent).clicked() {
                        let raw = self.token_input.trim().to_string();
                        if raw.is_empty() {
                            self.token_state = ("Вставь токен в поле выше.".into(), false);
                        } else {
                            self.token_state = ("Проверяю токен…".into(), false);
                            let tx = self.eng.tx.clone();
                            std::thread::spawn(move || {
                                let _ = tx.send(Event::Token(twitch::validate_token(&raw)));
                            });
                        }
                    }
                    if w::button(ui, p, "Отключить", Kind::Soft).clicked() {
                        cfg.token.clear();
                        cfg.token_login.clear();
                        cfg.token_client.clear();
                        self.token_state = ("Аккаунт отключён.".into(), false);
                    }
                });
                ui.label(egui::RichText::new(&self.token_state.0).font(w::f(12.5)).color(if self.token_state.1 { p.ok } else { p.muted }));
                ui.horizontal(|ui| {
                    if w::button(ui, p, "Где взять токен", Kind::Soft).on_hover_text(TOKEN_SITE).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(TOKEN_SITE));
                    }
                    if w::button(ui, p, "Свой ключ на dev.twitch.tv", Kind::Ghost).on_hover_text("Официальный путь Twitch: зарегистрировать своё приложение и выпустить токен самому. Дольше, зато без сторонних сайтов.").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab("https://dev.twitch.tv/console/apps"));
                    }
                });
                w::wrap(ui, p, "«Где взять токен» откроет twitchtokengenerator.com. Там выбери Custom Scope Token, включи только clips:edit, нажми Generate Token, войди в свой Twitch и скопируй строку Access Token. Потом «Вставить» и «Подключить» здесь. Токен даёт право только создавать клипы от твоего имени, пароль от аккаунта программе не нужен.", 12.5, true);
                ui.horizontal(|ui| {
                    w::label(ui, p, "Создавать клип на Twitch с моего аккаунта", 13.5, false);
                    w::toggle(ui, p, &mut cfg.twitch_clips);
                });
            });
            section(ui, p, "Шкала оценки, от 0 до 100", |ui| {
                w::wrap(ui, p, SCALE_TEXT, 12.5, true);
            });
            if serde_json::to_string(&cfg).unwrap_or_default() != before {
                let mut s = self.store.lock().unwrap();
                let streamers = s.cfg.streamers.clone();
                s.cfg = cfg;
                s.cfg.streamers = streamers;
                s.save();
            }
        });
    }

    fn page_base(&mut self, ui: &mut Ui, p: &Pal) {
        ui.horizontal(|ui| {
            if w::button(ui, p, "Обновить базу", Kind::Accent).clicked() {
                self.say("Собираю базу стримеров, это пара минут…");
                self.eng.build_base();
            }
            if w::button(ui, p, "Добавить в слежение", Kind::Soft).clicked() {
                match self.base_sel.clone() {
                    Some(l) => self.add_streamer(Some(l)),
                    None => self.say("Выбери стримера в базе."),
                }
            }
        });
        ui.add_space(6.0);
        let rows: Vec<Vec<String>> = self
            .base
            .iter()
            .enumerate()
            .map(|(i, r)| vec![(i + 1).to_string(), if r.name.is_empty() { r.login.clone() } else { r.name.clone() }, human(r.followers), human(r.clip_views), human(r.yt_views), r.score.to_string(), if r.live { "в эфире".into() } else { String::new() }])
            .collect();
        let ids: Vec<String> = self.base.iter().map(|r| r.login.clone()).collect();
        let h = ui.available_height() - 70.0;
        simple_table(ui, p, "base", &[("№", 44.0), ("Стример", 0.0), ("Фолловеры", 110.0), ("Клипы Twitch за неделю", 170.0), ("Нарезки на YouTube", 150.0), ("Балл", 70.0), ("Эфир", 80.0)], &rows, &ids, &mut self.base_sel, h, "Базы пока нет: нажми «Обновить базу»");
        ui.add_space(6.0);
        w::wrap(ui, p, "Балл показывает, насколько стример подходит для нарезок: просмотры его клипов на Twitch за неделю, просмотры роликов по запросу «ник нарезка» на YouTube и число фолловеров.", 12.5, true);
    }

    fn page_log(&mut self, ui: &mut Ui, p: &Pal) {
        egui::Frame::new().fill(p.field).corner_radius(12).inner_margin(10).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            egui::ScrollArea::vertical().id_salt("log").stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                if self.logs.is_empty() {
                    w::label(ui, p, "Здесь появятся сообщения о работе: что найдено, что сохранено, что не получилось.", 13.0, true);
                }
                for l in &self.logs {
                    ui.label(egui::RichText::new(l).monospace().color(p.text));
                }
            });
        });
    }
}

fn section(ui: &mut Ui, p: &Pal, title: &str, body: impl FnOnce(&mut Ui)) {
    ui.add_space(6.0);
    ui.label(egui::RichText::new(title).font(w::fb(14.0)).color(p.muted));
    w::card(p).show(ui, |ui| {
        ui.set_width(ui.available_width());
        body(ui);
    });
    ui.add_space(4.0);
}

/// Простая таблица с выбором одной строки.
fn simple_table(ui: &mut Ui, p: &Pal, id: &str, cols: &[(&str, f32)], rows: &[Vec<String>], ids: &[String], sel: &mut Option<String>, h: f32, empty: &str) {
    let full = ui.available_width();
    let fixed: f32 = cols.iter().map(|c| c.1).sum();
    let flex = (full - fixed - 24.0).max(120.0);
    let cw = |c: &(&str, f32)| if c.1 == 0.0 { flex } else { c.1 };
    let (outer, _) = ui.allocate_exact_size(vec2(full, h.max(100.0)), Sense::hover());
    ui.painter().rect_filled(outer, CornerRadius::same(12), p.field);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(outer.shrink(6.0)).layout(egui::Layout::top_down(egui::Align::Min)));
    let (hr, _) = inner.allocate_exact_size(vec2(outer.width() - 12.0, 32.0), Sense::hover());
    inner.painter().rect_filled(hr, CornerRadius::same(8), p.soft);
    let mut x = hr.left() + 10.0;
    for c in cols {
        inner.painter().text(pos2(x + 4.0, hr.center().y), Align2::LEFT_CENTER, c.0, w::fb(12.0), p.muted);
        x += cw(c);
    }
    if rows.is_empty() {
        inner.add_space(28.0);
        inner.vertical_centered(|ui| {
            w::label(ui, p, empty, 13.5, true);
        });
        return;
    }
    egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show_rows(&mut inner, 38.0, rows.len(), |ui, range| {
        for i in range {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
            let on = sel.as_deref() == Some(ids[i].as_str());
            let hov = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
            let st = ui.ctx().animate_bool_with_time(resp.id.with("s"), on, 0.15);
            let base = if i % 2 == 1 { p.stripe } else { p.field };
            ui.painter().rect_filled(r.shrink2(vec2(0.0, 1.5)), CornerRadius::same(8), w::lerp(w::lerp(base, p.soft_hover, hov * 0.8), p.sel, st));
            let mut x = r.left() + 10.0;
            for (k, c) in cols.iter().enumerate() {
                let cell = Rect::from_min_size(pos2(x, r.top()), vec2(cw(c) - 8.0, r.height()));
                let g = ui.painter().layout(rows[i][k].clone(), w::f(13.5), p.text, f32::INFINITY);
                ui.painter().with_clip_rect(cell.intersect(ui.clip_rect())).galley(pos2(cell.left() + 4.0, cell.center().y - g.size().y / 2.0), g, p.text);
                x += cw(c);
            }
            if resp.clicked() {
                *sel = Some(ids[i].clone());
            }
        }
    });
}

/// Лого: два глаза, которые смотрят по сторонам и моргают по кругу.
pub fn logo(ui: &mut Ui, p: &Pal, size: f32, now: f64) {
    let (r, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let (dx, open) = eyes(now % LOOP);
    let pnt = ui.painter();
    pnt.rect_filled(r, CornerRadius::same((size * 0.28) as u8), p.accent);
    let ew = size * 0.13;
    let eh = (size * 0.36 * open).max(ew);
    for cx in [0.38, 0.64] {
        let c = pos2(r.left() + size * (cx + dx), r.center().y);
        pnt.rect_filled(Rect::from_center_size(c, vec2(ew, eh)), CornerRadius::same((ew / 2.0) as u8), Color32::WHITE);
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
}

const KEYS: &[(f64, f32, f32)] = &[
    (0.0, 0.0, 1.0), (1.2, 0.0, 1.0), (1.45, -0.09, 1.0), (2.5, -0.09, 1.0), (2.85, 0.09, 1.0), (3.9, 0.09, 1.0), (4.15, 0.0, 1.0), (4.9, 0.0, 1.0),
    (4.98, 0.0, 0.1), (5.08, 0.0, 1.0), (5.5, 0.0, 1.0), (5.58, 0.0, 0.1), (5.68, 0.0, 1.0), (7.0, 0.0, 1.0),
];
const LOOP: f64 = 7.0;

fn eyes(t: f64) -> (f32, f32) {
    for k in KEYS.windows(2) {
        let (a, b) = (k[0], k[1]);
        if a.0 <= t && t <= b.0 {
            let mut u = if b.0 > a.0 { ((t - a.0) / (b.0 - a.0)) as f32 } else { 1.0 };
            u = u * u * (3.0 - 2.0 * u);
            return (a.1 + (b.1 - a.1) * u, a.2 + (b.2 - a.2) * u);
        }
    }
    (0.0, 1.0)
}

pub fn fmt_len(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn human(n: u64) -> String {
    match n {
        n if n >= 1_000_000 => format!("{:.1} млн", n as f64 / 1e6),
        n if n >= 1_000 => format!("{:.0} тыс", n as f64 / 1e3),
        n => n.to_string(),
    }
}

/// Сайт, где выпускают токен Twitch с нужным правом (автор — swiftyspiffy, он же автор TwitchLib).
pub const TOKEN_SITE: &str = "https://twitchtokengenerator.com/";

/// Telegram-канал приложения: кнопка под названием и в настройках.
pub const TG_CHANNEL: &str = "https://t.me/Fast_Clipper";

pub fn open_path(p: &str) {
    let mut c = std::process::Command::new("explorer");
    c.arg(p.replace('/', "\\"));
    let _ = c.spawn();
}

pub fn reveal(p: &str) {
    let mut c = std::process::Command::new("explorer");
    c.arg(format!("/select,{}", p.replace('/', "\\")));
    let _ = c.spawn();
}

// ---------- для проверки ----------

impl App {
    pub fn now(&self) -> f64 {
        self.t_start.elapsed().as_secs_f64()
    }

    pub fn test_page(&mut self, i: usize, now: f64) {
        self.page_from = self.page;
        self.page = i;
        self.page_t0 = now;
    }

    pub fn test_yt_clips(&mut self) {
        self.yt_view = 1;
    }

    pub fn test_visible(&self) -> usize {
        self.visible(0).len()
    }

    pub fn test_open_first(&mut self, now: f64) {
        let first = self.visible(0).first().cloned();
        self.open_editor(first, now);
    }

    pub fn test_status(&self) -> String {
        self.status.clone()
    }

    pub fn test_edited_file(&self) -> Option<String> {
        self.store.lock().unwrap().clips.iter().find(|c| c.edited()).and_then(|c| c.files.first().cloned())
    }

    pub fn test_kind(&mut self, k: usize) {
        self.kind = k;
    }

    pub fn test_theme(&mut self, ctx: &egui::Context, name: &str) {
        self.theme = name.into();
        self.pal = w::palette(name);
        w::apply_style(ctx, &self.pal);
    }
}
