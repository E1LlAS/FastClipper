//! Экран редактора: ролик с рамками, шкала времени, инструменты и окно «Что получится».
use crate::edit::{self, Banner, Edit, Layer, Presets, Rect4, Src, Text, MODES, SUB_ANIMS, TEXT_ANIMS};
use crate::engine::{Engine, Event};
use crate::extra;
use crate::paint;
use crate::player::Player;
use crate::store::{self, Clip, Shared};
use crate::subs::{self, Phrase};
use crate::w::{self, Kind, Pal};
use egui::{pos2, vec2, Align2, Color32, ColorImage, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui};
use image::RgbaImage;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const TOOLS: &[&str] = &["Рамки", "Надписи", "Субтитры", "Баннер", "СДВГ-видео"];
const RECT_COLORS: &[u32] = &[0xff7a59, 0x4cc38a, 0x5aa9ff, 0xf5c542, 0xc77dff];

fn rc(i: usize) -> Color32 {
    let v = RECT_COLORS[i % RECT_COLORS.len()];
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

#[derive(Clone, Copy)]
enum Grab {
    Move(usize, [f64; 2], edit::Rect4),
    Size(usize, [f64; 2]),
    New([f64; 2]),
}

#[derive(Clone, Copy, PartialEq)]
enum LineDrag {
    A,
    B,
    Pos,
    Banner(usize, f64),
    /// фраза субтитров: номер, что тянем (0 — целиком, 1 — начало, 2 — конец), смещение от начала фразы
    Sub(usize, u8, f64),
}

pub struct EditorUi {
    store: Shared,
    eng: Engine,
    ctx: egui::Context,
    pub e: Edit,
    clip: Option<Clip>,
    player: Player,
    frame_img: Option<(usize, usize, Vec<u8>)>,
    frame_tex: Option<TextureHandle>,
    blur_tex: Option<TextureHandle>,
    stock_tex: Option<TextureHandle>,
    /// СДВГ-видео в окне «Что получится» играет вместе с клипом
    stock_play: crate::player::StockLoop,
    textures: HashMap<String, (TextureHandle, [usize; 2])>,
    tool: usize,
    tool_t0: f64,
    tool_from: usize,
    scale: f32,
    grab: Option<Grab>,
    line_drag: Option<LineDrag>,
    out_drag: Option<(Pos2, [f64; 2], bool)>,
    div_drag: Option<usize>,
    desc: String,
    text_input: String,
    text_font: String,
    text_color: usize,
    text_size: f32,
    text_anim: usize,
    presets: Presets,
    preset_pick: String,
    preset_name: String,
    /// тянем картинку в рамке на «Что получится»: номер рамки, с какой части ролика начали, где рамка на результате
    foot_drag: Option<(usize, Rect4, [f32; 4])>,
    banner_files: Vec<String>,
    banner_pick: usize,
    bn_next: Banner,
    stock_files: Vec<String>,
    stock_dl: usize,
    stock_busy: bool,
    sub_quality: usize,
    sub_lang: usize,
    sub_per: usize,
    sub_sel: Option<usize>,
    sub_list_h: f32,
    last_seek: std::time::Instant,
    pending_seek: Option<f64>,
    scroll_tools: bool,
    sub_note: (String, bool),
    sub_busy: bool,
    sub_stop: Arc<AtomicBool>,
    exporting: bool,
    last_saved: Option<String>,
    pub want_editor: bool,
    pub saved_now: bool,
    assets_at: f64,
}

fn folder(store: &Shared, name: &str) -> PathBuf {
    let p = Path::new(&store.lock().unwrap().cfg.out_dir).join(name);
    let _ = std::fs::create_dir_all(&p);
    p
}

fn list_files(dir: &Path, exts: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.rsplit_once('.').is_some_and(|(_, x)| exts.contains(&x.to_lowercase().as_str())))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn t_fmt(sec: f64) -> String {
    let s = sec.max(0.0);
    format!("{}:{:02}.{}", s as u64 / 60, s as u64 % 60, ((s * 10.0) as u64) % 10)
}

impl EditorUi {
    pub fn new(store: Shared, eng: Engine) -> Self {
        let fonts = paint::available();
        let font = fonts.first().map(|s| s.to_string()).unwrap_or_default();
        let scale = store.lock().unwrap().cfg.editor_scale.clamp(0.6, 1.8);
        Self {
            store,
            eng,
            ctx: egui::Context::default(),
            e: Edit::default(),
            clip: None,
            player: Player::default(),
            frame_img: None,
            frame_tex: None,
            blur_tex: None,
            stock_tex: None,
            stock_play: Default::default(),
            textures: HashMap::new(),
            tool: 0,
            tool_t0: -10.0,
            tool_from: 0,
            scale,
            grab: None,
            line_drag: None,
            out_drag: None,
            div_drag: None,
            desc: String::new(),
            text_input: String::new(),
            text_font: font,
            text_color: 0,
            text_size: 80.0,
            text_anim: 0,
            presets: Presets::load(),
            preset_pick: String::new(),
            preset_name: String::new(),
            foot_drag: None,
            banner_files: vec![],
            banner_pick: 0,
            bn_next: Banner { path: String::new(), x: 0.5, y: 0.78, w: 0.7, t: 1.0, d: 5.0, max: 60.0, video: false, pause: false, aspect: 4.0, anim: edit::BANNER_ANIMS[0].into(), out: edit::BANNER_OUTS[0].into(), vol: 1.0, sound: false, blur: false },
            stock_files: vec![],
            stock_dl: 0,
            stock_busy: false,
            sub_quality: 0,
            sub_lang: 0,
            sub_per: 2,
            sub_sel: None,
            sub_list_h: 320.0,
            last_seek: std::time::Instant::now(),
            pending_seek: None,
            scroll_tools: false,
            sub_note: ("Субтитров пока нет. Нажми «Распознать речь»: приложение послушает выбранный отрезок клипа и расставит фразы по времени.".into(), false),
            sub_busy: false,
            sub_stop: Arc::new(AtomicBool::new(false)),
            exporting: false,
            last_saved: None,
            want_editor: false,
            saved_now: false,
            assets_at: -10.0,
        }
    }

    pub fn ctx(&self) -> &egui::Context {
        &self.ctx
    }

    pub fn leave(&mut self) {
        self.player.stop();
        if !self.e.path.is_empty() {
            self.player.seek(self.player.pos);
        }
    }

    fn say(&self, t: impl Into<String>) {
        self.eng.emit(Event::Say(t.into()));
    }

    /// Открывает клип. Возвращает сообщение для строки состояния.
    pub fn load(&mut self, c: &Clip) -> Result<Option<String>, String> {
        let path = if !c.src.is_empty() && Path::new(&c.src).exists() { Some(c.src.clone()) } else { c.file().cloned() };
        let Some(path) = path else { return Err("Файл клипа не найден: его удалили или переместили.".into()) };
        self.player.stop();
        let keep_sub = self.e.sub.clone();
        let stock = (self.e.stock.clone(), self.e.stock_size);
        self.e = Edit::open(&path);
        self.e.sub = keep_sub;
        (self.e.stock, self.e.stock_size) = stock;
        self.clip = Some(c.clone());
        self.desc = c.desc.clone();
        self.sub_sel = None;
        self.sub_note = ("Субтитров пока нет. Нажми «Распознать речь»: приложение послушает выбранный отрезок клипа и расставит фразы по времени.".into(), false);
        self.sub_stop.store(true, Ordering::SeqCst);
        self.frame_img = None;
        self.frame_tex = None;
        let mut note = None;
        if let Some(pr) = self.presets.auto.clone().and_then(|n| self.presets.get(&n).cloned()) {
            note = Some(self.apply_preset_now(&pr));
        }
        self.player.open(&path, self.e.size);
        self.player.set_volume(self.e.volume);
        self.refresh_assets();
        if let Some(n) = note {
            return Ok(Some(n));
        }
        Ok(if self.e.mode == "frame" { Some("Этот клип уже вертикальный, исходника у него нет. Его можно обрезать по времени и по рамке.".into()) } else { None })
    }

    pub fn refresh_assets(&mut self) {
        self.banner_files = list_files(&folder(&self.store, "баннеры"), &[edit::IMG_EXT, edit::VID_EXT].concat());
        self.stock_files = list_files(&folder(&self.store, "стоки"), edit::VID_EXT);
        if self.banner_pick >= self.banner_files.len() {
            self.banner_pick = 0;
        }
        if self.e.stock.is_none() {
            if let Some(f) = self.stock_files.first().cloned() {
                self.pick_stock(&f);
            }
        }
    }

    /// Ставит пресет на открытый клип и обновляет картинки, которые от него зависят. Возвращает строку для подсказки.
    fn apply_preset_now(&mut self, pr: &edit::Preset) -> String {
        let miss = self.e.apply_preset(pr);
        if let Some(st) = self.e.stock.clone() {
            self.pick_stock(&st);
        }
        if self.need_blur() {
            self.make_blur();
        }
        self.player.set_volume(self.e.volume);
        self.preset_pick = pr.name.clone();
        if miss.is_empty() { format!("Пресет «{}» поставлен.", pr.name) } else { format!("Пресет «{}» поставлен, но не нашлось: {}.", pr.name, miss.join(", ")) }
    }

    /// Строка пресетов: выбрать, поставить, сохранить текущую настройку, удалить, ставить каждому новому клипу.
    fn presets_row(&mut self, ui: &mut Ui, p: &Pal) {
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, "Пресет", 12.5, true);
            let names: Vec<String> = self.presets.list.iter().map(|x| x.name.clone()).collect();
            let shown = if self.preset_pick.is_empty() { "выбери".to_string() } else { self.preset_pick.clone() };
            egui::ComboBox::from_id_salt("preset").selected_text(shown).width(150.0).show_ui(ui, |ui| {
                if names.is_empty() {
                    ui.label("Пока нет пресетов");
                }
                for n in &names {
                    let auto = self.presets.auto.as_deref() == Some(n.as_str());
                    ui.selectable_value(&mut self.preset_pick, n.clone(), if auto { format!("{n} · для новых") } else { n.clone() });
                }
            });
            let has = self.presets.get(&self.preset_pick).cloned();
            if w::button(ui, p, "Поставить", Kind::Soft).clicked() {
                match has.clone() {
                    Some(pr) => {
                        let t = self.apply_preset_now(&pr);
                        self.say(t);
                    }
                    None => self.say("Выбери пресет в списке."),
                }
            }
            if has.is_some() && w::button(ui, p, "Удалить", Kind::Ghost).clicked() {
                let n = self.preset_pick.clone();
                self.presets.remove(&n);
                self.preset_pick.clear();
                self.say(format!("Пресет «{n}» удалён."));
            }
            if let Some(pr) = &has {
                let mut auto = self.presets.auto.as_deref() == Some(pr.name.as_str());
                if w::check(ui, p, &mut auto, "Ставить каждому новому клипу").changed() {
                    self.presets.auto = auto.then(|| pr.name.clone());
                    self.presets.save();
                }
            }
            ui.add_space(10.0);
            let r = w::input(ui, p, &mut self.preset_name, "название нового пресета", 190.0);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if w::button(ui, p, "Сохранить как пресет", Kind::Soft).clicked() || enter {
                let n = self.preset_name.trim().to_string();
                if n.is_empty() {
                    self.say("Впиши название пресета, например «Вебка сверху».");
                } else {
                    let again = self.presets.get(&n).is_some();
                    self.presets.put(self.e.to_preset(&n));
                    self.preset_pick = n.clone();
                    self.preset_name.clear();
                    self.say(if again { format!("Пресет «{n}» обновлён.") } else { format!("Пресет «{n}» сохранён: вид клипа, рамки, СДВГ, субтитры, надписи и баннеры.") });
                }
            }
        });
    }

    fn pick_stock(&mut self, name: &str) {
        let path = if Path::new(name).is_absolute() { PathBuf::from(name) } else { folder(&self.store, "стоки").join(name) };
        if !path.is_file() {
            return;
        }
        let tmp = std::env::temp_dir().join("fc_stock_preview.jpg");
        let r = crate::ff::run(&["-ss", "3", "-i", &path.to_string_lossy(), "-frames:v", "1", "-vf", "scale=480:-2", &tmp.to_string_lossy()]);
        self.e.stock = Some(path.to_string_lossy().into());
        self.stock_play.reset();
        if crate::ff::ok(&r) {
            if let Ok(img) = image::open(&tmp) {
                let img = img.to_rgb8();
                self.e.stock_size = (img.width(), img.height());
                self.stock_tex = Some(self.ctx.load_texture("stock", ColorImage::from_rgb([img.width() as usize, img.height() as usize], img.as_raw()), TextureOptions::LINEAR));
            }
        }
    }

    /// Текстура картинки с кэшем по ключу.
    fn tex(&mut self, key: &str, make: impl FnOnce() -> Option<RgbaImage>) -> Option<(egui::TextureId, [usize; 2])> {
        tex_in(&self.ctx, &mut self.textures, key, make)
    }

    fn banner_image(path: &str) -> Option<RgbaImage> {
        let lower = path.to_lowercase();
        if edit::VID_EXT.iter().any(|x| lower.ends_with(x)) {
            let tmp = std::env::temp_dir().join(format!("fc_banner_{:x}.png", crc32fast::hash(path.as_bytes())));
            if !tmp.exists() {
                let pre: Vec<&str> = if lower.ends_with(".webm") { vec!["-c:v", "libvpx-vp9"] } else { vec![] };
                let mut a = pre.clone();
                a.extend(["-ss", "1", "-i", path, "-frames:v", "1", &tmp.to_string_lossy()].iter().map(|s| &**s).collect::<Vec<_>>());
                let tmp_s = tmp.to_string_lossy().to_string();
                let mut args: Vec<String> = pre.iter().map(|s| s.to_string()).collect();
                args.extend(["-ss".into(), "1".into(), "-i".into(), path.into(), "-frames:v".into(), "1".into(), tmp_s.clone()]);
                crate::ff::run(&args);
                if !tmp.exists() {
                    let mut args: Vec<String> = pre.iter().map(|s| s.to_string()).collect();
                    args.extend(["-i".into(), path.into(), "-frames:v".into(), "1".into(), tmp_s]);
                    crate::ff::run(&args);
                }
            }
            image::open(&tmp).ok().map(|i| i.to_rgba8())
        } else {
            image::open(path).ok().map(|i| i.to_rgba8())
        }
    }

    // ---------- события из фона ----------

    pub fn event(&mut self, e: Event) -> Option<String> {
        match e {
            Event::Stock(r) => {
                self.stock_busy = false;
                match r {
                    Ok(p) => {
                        self.refresh_assets();
                        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        self.pick_stock(&name);
                        Some(format!("Сток готов: {name}. Включи «СДВГ-видео»."))
                    }
                    Err(e) => Some(format!("Сток не скачался: {e}")),
                }
            }
            Event::SubsStep(t) => {
                if self.sub_busy {
                    self.sub_note = (t, false);
                }
                None
            }
            Event::Subs(r, path) => {
                self.sub_busy = false;
                if path != self.e.path {
                    return None;
                }
                match r {
                    Err(e) => self.sub_note = (format!("Не получилось: {e}."), true),
                    Ok(words) if words.is_empty() => self.sub_note = ("Речи в этом отрезке не нашлось. Фразы можно вписать руками в список ниже.".into(), false),
                    Ok(words) => {
                        self.e.words = words;
                        self.rechunk();
                    }
                }
                None
            }
            Event::Edited(r) => {
                self.exporting = false;
                match r {
                    Ok(c) => {
                        self.last_saved = c.files.first().cloned();
                        let tab = c.home();
                        self.store.lock().unwrap().add_clip(c);
                        self.saved_now = true;
                        Some(format!("Клип сохранён, он лежит на вкладке «{tab}» под кнопкой «Отредактированные». Кнопка «Показать в папке» откроет его."))
                    }
                    Err(e) => Some(format!("Клип не сохранился: {e}")),
                }
            }
            _ => None,
        }
    }

    fn rechunk(&mut self) {
        if self.e.words.is_empty() {
            return;
        }
        self.e.subs = subs::chunk(&self.e.words, self.sub_per + 1);
        self.sub_sel = None;
        self.sub_note = (format!("Готово: {} фраз. Текст правится прямо в списке, время — перетаскиванием фраз на шкале времени.", self.e.subs.len()), false);
    }

    // ---------- кадр ----------

    fn pull_frame(&mut self) {
        if let Some(f) = self.player.poll() {
            let ci = ColorImage::from_rgb([f.w, f.h], &f.rgb);
            match &mut self.frame_tex {
                Some(t) if t.size() == [f.w, f.h] => t.set(ci, TextureOptions::LINEAR),
                _ => self.frame_tex = Some(self.ctx.load_texture("frame", ci, TextureOptions::LINEAR)),
            }
            self.frame_img = Some((f.w, f.h, f.rgb));
            if self.need_blur() {
                self.make_blur();
            }
        }
        if self.player.ended {
            self.player.ended = false;
            self.player.seek(self.e.a);
        }
        // СДВГ-видео идёт по часам клипа: раньше здесь стоял один неподвижный кадр футажа
        if self.e.has_sdvg() {
            if let Some(path) = self.e.stock.clone() {
                let t = (self.player.now_pos() - self.e.a).max(0.0);
                if let Some(f) = self.stock_play.update(&path, self.e.stock_size.1, t, self.player.playing) {
                    let ci = ColorImage::from_rgb([f.w, f.h], &f.rgb);
                    match &mut self.stock_tex {
                        Some(tx) if tx.size() == [f.w, f.h] => tx.set(ci, TextureOptions::LINEAR),
                        _ => self.stock_tex = Some(self.ctx.load_texture("stock", ci, TextureOptions::LINEAR)),
                    }
                }
                if self.stock_play.waiting() {
                    self.ctx.request_repaint_after(std::time::Duration::from_millis(40));
                }
            }
        }
    }

    /// Размытая копия кадра нужна для «С фоном», свободных рамок и баннеров с размытием фона.
    fn need_blur(&self) -> bool {
        self.e.mode == "fit" || (self.e.mode == "split" && self.e.rects.iter().any(|r| r.free)) || self.e.banners.iter().any(|b| b.pause && b.blur)
    }

    fn make_blur(&mut self) {
        let Some((w, h, rgb)) = &self.frame_img else { return };
        let Some(img) = image::RgbImage::from_raw(*w as u32, *h as u32, rgb.clone()) else { return };
        let img = match self.e.crop.filter(|_| self.e.mode == "fit") {
            Some(c) => image::imageops::crop_imm(&img, (c[0] * *w as f64) as u32, (c[1] * *h as f64) as u32, (((c[2] - c[0]) * *w as f64) as u32).max(2), (((c[3] - c[1]) * *h as f64) as u32).max(2)).to_image(),
            None => img,
        };
        let small = image::imageops::resize(&img, 45, 80, image::imageops::FilterType::Triangle);
        let mut b = image::imageops::blur(&small, 3.0);
        for p in b.pixels_mut() {
            for k in 0..3 {
                p[k] = (p[k] as f32 * 0.75) as u8;
            }
        }
        let ci = ColorImage::from_rgb([b.width() as usize, b.height() as usize], b.as_raw());
        match &mut self.blur_tex {
            Some(t) => t.set(ci, TextureOptions::LINEAR),
            None => self.blur_tex = Some(self.ctx.load_texture("blur", ci, TextureOptions::LINEAR)),
        }
    }

    // ---------- экран ----------

    pub fn show(&mut self, ui: &mut Ui, p: &Pal) {
        self.ctx = ui.ctx().clone();
        let now = ui.input(|i| i.time);
        if now - self.assets_at > 3.0 {
            self.assets_at = now;
            self.refresh_assets();
        }
        if let Some(t) = self.pending_seek {
            if self.last_seek.elapsed().as_millis() >= 90 {
                self.pending_seek = None;
                self.last_seek = std::time::Instant::now();
                self.player.seek(t);
            } else {
                ui.ctx().request_repaint();
            }
        }
        self.pull_frame();
        if self.player.playing {
            ui.ctx().request_repaint();
        }
        if self.e.path.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                w::title(ui, p, "Выбери клип на вкладке «Клипы» и нажми «Редактор»", 17.0);
                ui.add_space(6.0);
                w::label(ui, p, "Или дважды кликни по клипу в списке.", 13.5, true);
            });
            return;
        }
        let full = ui.available_rect_before_wrap();
        // правая колонка не зависит от масштаба рабочей области: кнопки под результатом должны помещаться
        let out_w = ((full.height() - 210.0).max(300.0) * 9.0 / 16.0).clamp(300.0, (full.width() * 0.36).max(300.0));
        let left_w = full.width() - out_w - 22.0;
        let left = Rect::from_min_size(full.min, vec2(left_w, full.height()));
        let right = Rect::from_min_size(pos2(full.right() - out_w, full.top()), vec2(out_w, full.height()));
        let mut lu = ui.new_child(egui::UiBuilder::new().max_rect(left).layout(egui::Layout::top_down(egui::Align::Min)));
        lu.set_clip_rect(left.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical().id_salt("edleft").auto_shrink([false, false]).show(&mut lu, |ui| {
            ui.set_width(left_w - 12.0);
            self.left(ui, p, now);
        });
        let mut ru = ui.new_child(egui::UiBuilder::new().max_rect(right).layout(egui::Layout::top_down(egui::Align::Min)));
        self.right(&mut ru, p);
        ui.allocate_rect(full, Sense::hover());
    }

    fn left(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        let title = self.clip.as_ref().map(|c| format!("{} · {}", c.login, c.title.chars().take(70).collect::<String>())).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(egui::RichText::new(title).font(w::fb(15.0)).color(p.text)).truncate());
        });
        ui.horizontal(|ui| {
            w::label(ui, p, "Рабочая область", 12.5, true);
            let mut s = (self.scale * 100.0).round();
            if ui.add(egui::Slider::new(&mut s, 60.0..=180.0).suffix("%").step_by(5.0).max_decimals(0)).changed() {
                self.scale = s / 100.0;
                self.store.lock().unwrap().cfg.editor_scale = self.scale;
            }
            if w::button(ui, p, "100%", Kind::Soft).clicked() {
                self.scale = 1.0;
                self.store.lock().unwrap().cfg.editor_scale = 1.0;
            }
        });
        self.presets_row(ui, p);
        let total = ui.available_width();
        let side = 230.0;
        let room_h = (ui.ctx().content_rect().height() * 0.42).max(220.0);
        let vw = (room_h * 16.0 / 9.0 * self.scale).min(total - side - 16.0).max(320.0);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(vw);
                let (vr, vresp) = ui.allocate_exact_size(vec2(vw, vw * 9.0 / 16.0), Sense::click_and_drag());
                self.source_view(ui, p, vr, &vresp);
                ui.add_space(4.0);
                self.timeline(ui, p, vw);
                ui.horizontal(|ui| {
                    let playing = self.player.playing;
                    if w::button_sized(ui, p, if playing { "Пауза" } else { "Смотреть" }, Kind::Accent, 110.0).clicked() {
                        self.toggle_play();
                    }
                    if w::button(ui, p, "Начало здесь", Kind::Soft).clicked() {
                        self.e.a = self.player.now_pos().min(self.e.b - 1.0);
                    }
                    if w::button(ui, p, "Конец здесь", Kind::Soft).clicked() {
                        self.e.b = self.player.now_pos().max(self.e.a + 1.0);
                    }
                    if w::button(ui, p, "Сбросить рамки", Kind::Soft).clicked() {
                        self.e.crop = None;
                        self.e.fill_x = 0.5;
                        self.e.default_rects();
                    }
                });
                ui.horizontal(|ui| {
                    w::label(ui, p, "Громкость клипа", 12.5, true);
                    let mut v = (self.e.volume * 100.0).round();
                    if ui.add(egui::Slider::new(&mut v, 0.0..=200.0).suffix("%").step_by(5.0).max_decimals(0)).changed() {
                        self.e.volume = v / 100.0;
                        self.player.set_volume(self.e.volume);
                    }
                    if (self.e.volume - 1.0).abs() > 0.01 && w::button(ui, p, "100%", Kind::Soft).clicked() {
                        self.e.volume = 1.0;
                        self.player.set_volume(1.0);
                    }
                });
                let stop = self.e.stop_total();
                let extra = if stop > 0.0 { format!(" + {stop:.1} с остановки под баннер = {:.1} с", self.e.span() + stop) } else { String::new() };
                w::label(ui, p, format!("Сейчас {} · отрезок {} – {}, длина {:.1} с{extra}", t_fmt(self.player.now_pos()), t_fmt(self.e.a), t_fmt(self.e.b), self.e.span()), 12.5, true);
            });
            ui.add_space(8.0);
            // вид клипа: справа от ролика и шкалы времени
            ui.vertical(|ui| {
                ui.set_width((total - vw - 24.0).clamp(side - 10.0, 300.0));
                ui.label(egui::RichText::new("Вид клипа").font(w::fb(13.5)).color(p.muted));
                ui.add_space(2.0);
                for (name, key) in MODES {
                    let on = self.e.mode == *key;
                    let resp = mode_button(ui, p, name, on);
                    if resp.clicked() && !on {
                        self.e.mode = key.to_string();
                        self.e.refit();
                        if self.e.mode == "split" {
                            self.set_tool(0, now);
                        }
                        if self.e.mode == "fit" {
                            self.make_blur();
                        }
                    }
                }
                ui.add_space(4.0);
                w::wrap(ui, p, edit::hint(&self.e.mode), 12.5, true);
                if self.tool == 2 {
                    ui.add_space(10.0);
                    self.sub_style(ui, p);
                }
            });
        });
        ui.add_space(8.0);
        if self.scroll_tools {
            self.scroll_tools = false;
            ui.scroll_to_cursor(Some(egui::Align::TOP));
        }
        let mut t = self.tool;
        if w::seg(ui, p, "tools", TOOLS, &mut t) {
            self.set_tool(t, now);
        }
        ui.add_space(4.0);
        // панель инструмента въезжает плавно
        let k = ((now - self.tool_t0) / 0.26).clamp(0.0, 1.0) as f32;
        let e = w::ease_out(k);
        let dir = if self.tool >= self.tool_from { 1.0 } else { -1.0 };
        let avail = ui.available_rect_before_wrap();
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(avail.translate(vec2(dir * (1.0 - e) * 28.0, 0.0))).id_salt(("tool", self.tool)).layout(egui::Layout::top_down(egui::Align::Min)));
        child.multiply_opacity(e.max(0.02));
        let r = w::panel(p).show(&mut child, |ui| {
            ui.set_width(avail.width() - 26.0);
            match self.tool {
                0 => self.tool_rects(ui, p),
                1 => self.tool_texts(ui, p),
                2 => self.tool_subs(ui, p),
                3 => self.tool_banner(ui, p),
                _ => self.tool_sdvg(ui, p),
            }
        });
        ui.allocate_space(vec2(avail.width(), r.response.rect.height()));
        if k < 1.0 {
            ui.ctx().request_repaint();
        }
    }

    fn set_tool(&mut self, t: usize, now: f64) {
        if t != self.tool {
            self.tool_from = self.tool;
            self.tool = t;
            self.tool_t0 = now;
        }
    }

    fn toggle_play(&mut self) {
        if self.player.playing {
            let pos = self.player.now_pos();
            self.player.stop();
            self.player.seek(pos);
            return;
        }
        let mut from = self.player.now_pos();
        if from < self.e.a || from >= self.e.b - 0.2 {
            from = self.e.a;
        }
        self.player.play(from, self.e.b);
    }

    // ---------- ролик и рамки ----------

    fn source_view(&mut self, ui: &mut Ui, p: &Pal, vr: Rect, resp: &egui::Response) {
        let pnt = ui.painter_at(vr);
        pnt.rect_filled(vr, CornerRadius::same(10), Color32::BLACK);
        let (w0, h0) = (self.e.size.0 as f32, self.e.size.1 as f32);
        let k = (vr.width() / w0).min(vr.height() / h0);
        let img = Rect::from_center_size(vr.center(), vec2(w0 * k, h0 * k));
        if let Some(t) = &self.frame_tex {
            pnt.image(t.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        let to = |r: edit::Rect4| Rect::from_min_max(pos2(img.left() + r[0] as f32 * img.width(), img.top() + r[1] as f32 * img.height()), pos2(img.left() + r[2] as f32 * img.width(), img.top() + r[3] as f32 * img.height()));
        let corners = |pnt: &egui::Painter, r: Rect, c: Color32| {
            for q in [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()] {
                pnt.rect_filled(Rect::from_center_size(q, vec2(10.0, 10.0)), CornerRadius::same(2), c);
                pnt.rect_stroke(Rect::from_center_size(q, vec2(10.0, 10.0)), CornerRadius::same(2), Stroke::new(1.0, Color32::BLACK), StrokeKind::Outside);
            }
        };
        match self.e.mode.as_str() {
            "fill" => {
                let r = to(self.e.fill_rect());
                pnt.rect_filled(Rect::from_min_max(img.min, pos2(r.left(), img.bottom())), 0.0, Color32::from_black_alpha(120));
                pnt.rect_filled(Rect::from_min_max(pos2(r.right(), img.top()), img.max), 0.0, Color32::from_black_alpha(120));
                pnt.rect_stroke(r, CornerRadius::same(2), Stroke::new(2.0, p.accent), StrokeKind::Inside);
            }
            "split" => {
                for (i, fr) in self.e.rects.iter().enumerate() {
                    let r = to(fr.rect);
                    let on = i == self.e.active;
                    pnt.rect_stroke(r, CornerRadius::same(2), Stroke::new(if on { 3.0 } else { 1.5 }, rc(i)), StrokeKind::Inside);
                    pnt.text(r.left_top() + vec2(6.0, 4.0), Align2::LEFT_TOP, fr.name.to_lowercase(), w::fb(12.0), rc(i));
                    if on {
                        corners(&pnt, r, rc(i));
                    }
                }
            }
            _ => {
                if let Some(c) = self.e.crop {
                    let r = to(c);
                    pnt.rect_stroke(r, CornerRadius::same(2), Stroke::new(3.0, p.accent), StrokeKind::Inside);
                    corners(&pnt, r, p.accent);
                }
            }
        }
        // мышь
        let pt = |pos: Pos2| [((pos.x - img.left()) / img.width()).clamp(0.0, 1.0) as f64, ((pos.y - img.top()) / img.height()).clamp(0.0, 1.0) as f64];
        if resp.drag_started() || (resp.clicked() && self.grab.is_none()) {
            if let Some(pos) = resp.interact_pointer_pos() {
                let [x, y] = pt(pos);
                let (tx, ty) = (10.0 / img.width() as f64, 10.0 / img.height() as f64);
                self.grab = None;
                for (i, r) in self.e.editable() {
                    let [x0, y0, x1, y1] = r;
                    let mut hit = None;
                    for (cx, cy, anchor) in [(x0, y0, [x1, y1]), (x1, y0, [x0, y1]), (x0, y1, [x1, y0]), (x1, y1, [x0, y0])] {
                        if (x - cx).abs() <= tx && (y - cy).abs() <= ty {
                            hit = Some(anchor);
                        }
                    }
                    if let (Some(a), true) = (hit, self.e.mode != "fill") {
                        self.grab = Some(Grab::Size(i, a));
                    } else if x0 - tx <= x && x <= x1 + tx && y0 - ty <= y && y <= y1 + ty {
                        self.grab = Some(Grab::Move(i, [x, y], r));
                    }
                    if self.grab.is_some() {
                        if self.e.mode == "split" {
                            self.e.active = i;
                        }
                        break;
                    }
                }
                if self.grab.is_none() {
                    self.grab = Some(Grab::New([x, y]));
                }
                if resp.clicked() {
                    self.apply_grab(x, y);
                    self.end_grab();
                }
            }
        }
        if resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let [x, y] = pt(pos);
                self.apply_grab(x, y);
            }
        }
        if resp.drag_stopped() {
            self.end_grab();
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(match self.grab {
                Some(Grab::Move(..)) => egui::CursorIcon::Grabbing,
                Some(Grab::Size(..)) => egui::CursorIcon::ResizeNwSe,
                _ => egui::CursorIcon::Crosshair,
            });
        }
    }

    fn apply_grab(&mut self, x: f64, y: f64) {
        let Some(g) = self.grab else { return };
        match g {
            Grab::Move(i, p0, r) => {
                let (dx, dy) = (x - p0[0], y - p0[1]);
                let (w, h) = (r[2] - r[0], r[3] - r[1]);
                let nx = (r[0] + dx).clamp(0.0, 1.0 - w);
                let ny = (r[1] + dy).clamp(0.0, 1.0 - h);
                self.e.set_rect(i, [nx, ny, nx + w, ny + h]);
            }
            Grab::Size(i, a) => {
                if self.e.mode == "split" && self.e.rects[i].free {
                    let r = [a[0].min(x), a[1].min(y), a[0].max(x), a[1].max(y)];
                    if r[2] - r[0] > 0.04 && r[3] - r[1] > 0.04 {
                        self.e.set_rect(i, r);
                    }
                } else if self.e.mode == "split" {
                    let hh = self.e.heights(self.e.main_h())[i] as f64;
                    let r = self.e.anchored(a[0], a[1], x, y, 1080.0 / hh);
                    self.e.set_rect(i, r);
                } else {
                    let r = [a[0].min(x), a[1].min(y), a[0].max(x), a[1].max(y)];
                    if r[2] - r[0] > 0.03 && r[3] - r[1] > 0.03 {
                        self.e.crop = Some(r);
                    }
                }
            }
            Grab::New(p0) => {
                let r = [p0[0].min(x), p0[1].min(y), p0[0].max(x), p0[1].max(y)];
                match self.e.mode.as_str() {
                    "fill" => self.e.fill_x = x,
                    "split" => {
                        if self.e.rects[self.e.active].free {
                            if r[2] - r[0] > 0.04 && r[3] - r[1] > 0.04 {
                                self.e.rects[self.e.active].rect = r;
                            }
                        } else if r[2] - r[0] > 0.04 {
                            let hh = self.e.heights(self.e.main_h())[self.e.active] as f64;
                            self.e.rects[self.e.active].rect = self.e.aspect(r, 1080.0 / hh);
                        }
                    }
                    _ => self.e.crop = Some(r),
                }
            }
        }
        if self.need_blur() {
            self.make_blur();
        }
    }

    fn end_grab(&mut self) {
        if let Some(Grab::New(_)) = self.grab {
            if let Some(c) = self.e.crop {
                if self.e.mode != "fill" && self.e.mode != "split" && (c[2] - c[0] < 0.08 || c[3] - c[1] < 0.08) {
                    self.e.crop = None;
                }
            }
        }
        self.grab = None;
    }

    // ---------- шкала времени ----------

    fn timeline(&mut self, ui: &mut Ui, p: &Pal, width: f32) {
        // сверху вниз: метки времени, отрезок клипа, дорожка баннеров, дорожка субтитров
        let (r, resp) = ui.allocate_exact_size(vec2(width, 118.0), Sense::click_and_drag());
        let pnt = ui.painter_at(r);
        let dur = self.e.dur.max(0.01);
        let (l, rr) = (r.left() + 8.0, r.right() - 8.0);
        let x = |t: f64| l + (rr - l) * (t / dur) as f32;
        let tt = |px: f32| (((px - l) / (rr - l)) as f64 * dur).clamp(0.0, dur);
        let ruler = r.top() + 12.0;
        let track = Rect::from_min_max(pos2(l, r.top() + 20.0), pos2(rr, r.top() + 40.0));
        let lane_b = Rect::from_min_max(pos2(l, r.top() + 48.0), pos2(rr, r.top() + 72.0));
        let lane_s = Rect::from_min_max(pos2(l, r.top() + 80.0), pos2(rr, r.top() + 112.0));
        // метки времени
        let step = [1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0].into_iter().find(|s| (rr - l) as f64 / (dur / s) >= 56.0).unwrap_or(600.0);
        let mut t = 0.0;
        while t <= dur + 1e-6 {
            let xx = x(t);
            pnt.line_segment([pos2(xx, ruler + 2.0), pos2(xx, ruler + 6.0)], Stroke::new(1.0, p.muted));
            pnt.text(pos2(xx + 3.0, ruler - 1.0), Align2::LEFT_BOTTOM, t_fmt(t).trim_end_matches(".0").to_string(), w::f(10.5), p.muted);
            t += step;
        }
        pnt.rect_filled(track, CornerRadius::same(6), p.soft);
        pnt.rect_filled(Rect::from_min_max(pos2(x(self.e.a), track.top()), pos2(x(self.e.b), track.bottom())), CornerRadius::same(6), p.accent.gamma_multiply(0.85));
        for lane in [lane_b, lane_s] {
            pnt.rect_filled(lane, CornerRadius::same(6), p.soft.gamma_multiply(0.55));
        }
        if self.e.banners.is_empty() {
            pnt.text(lane_b.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, "баннеры", w::f(11.0), p.muted);
        }
        if self.e.subs.is_empty() {
            pnt.text(lane_s.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, "субтитры", w::f(11.0), p.muted);
        }
        // баннеры
        for (i, bn) in self.e.banners.iter().enumerate() {
            let t0 = (self.e.a + bn.t).min(self.e.b);
            let x0 = x(t0);
            let x1 = x((t0 + bn.d).min(self.e.b)).max(x0 + 10.0);
            let br = Rect::from_min_max(pos2(x0, lane_b.top() + 3.0), pos2(x1, lane_b.bottom() - 3.0));
            pnt.rect_filled(br, CornerRadius::same(4), if bn.pause { Color32::from_rgb(0xff, 0x7a, 0x59) } else { Color32::from_rgb(0xf5, 0xc5, 0x42) });
            let name = Path::new(&bn.path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            pnt.with_clip_rect(br).text(br.left_center() + vec2(5.0, 0.0), Align2::LEFT_CENTER, name, w::fb(11.0), Color32::from_rgb(40, 24, 10));
            if self.e.layer == Some(Layer::Banner(i)) {
                pnt.rect_stroke(br, CornerRadius::same(4), Stroke::new(1.5, p.text), StrokeKind::Outside);
            }
        }
        // фразы субтитров: середину тянут, чтобы сдвинуть, края — чтобы растянуть
        let hover = resp.hover_pos();
        for (i, ph) in self.e.subs.iter().enumerate() {
            let x0 = x(ph.t0);
            let x1 = x(ph.t1).max(x0 + 6.0);
            let sr = Rect::from_min_max(pos2(x0, lane_s.top() + 3.0), pos2(x1, lane_s.bottom() - 3.0));
            let on = self.sub_sel == Some(i);
            let hot = hover.is_some_and(|h| sr.expand(2.0).contains(h));
            pnt.rect_filled(sr, CornerRadius::same(5), if on { p.ok } else { w::lerp(p.ok.gamma_multiply(0.55), p.ok, if hot { 0.4 } else { 0.0 }) });
            pnt.with_clip_rect(sr.shrink(2.0)).text(sr.left_center() + vec2(5.0, 0.0), Align2::LEFT_CENTER, &ph.text, w::fb(11.0), Color32::from_rgb(10, 30, 20));
            if on {
                pnt.rect_stroke(sr, CornerRadius::same(5), Stroke::new(1.5, p.text), StrokeKind::Outside);
                for ex in [sr.left(), sr.right()] {
                    pnt.rect_filled(Rect::from_center_size(pos2(ex, sr.center().y), vec2(4.0, sr.height() - 8.0)), CornerRadius::same(2), p.text);
                }
            }
            if let Some(h) = hover {
                if sr.expand(2.0).contains(h) {
                    let edge = (h.x - sr.left()).abs() < 6.0 || (h.x - sr.right()).abs() < 6.0;
                    ui.ctx().set_cursor_icon(if edge { egui::CursorIcon::ResizeHorizontal } else { egui::CursorIcon::Grab });
                }
            }
        }
        for t in [self.e.a, self.e.b] {
            pnt.rect_filled(Rect::from_center_size(pos2(x(t), track.center().y), vec2(8.0, 28.0)), CornerRadius::same(3), p.text);
        }
        let pos = self.player.now_pos();
        pnt.line_segment([pos2(x(pos), ruler + 4.0), pos2(x(pos), lane_s.bottom())], Stroke::new(2.0, p.live));
        pnt.circle_filled(pos2(x(pos), ruler + 4.0), 4.0, p.live);
        if resp.drag_started() || resp.clicked() {
            if let Some(pp) = resp.interact_pointer_pos() {
                let t = tt(pp.x);
                let span = dur * 10.0 / r.width() as f64;
                self.line_drag = None;
                if pp.y >= lane_s.top() - 2.0 {
                    for i in (0..self.e.subs.len()).rev() {
                        let ph = &self.e.subs[i];
                        let (x0, x1) = (x(ph.t0), x(ph.t1).max(x(ph.t0) + 6.0));
                        if x0 - 4.0 <= pp.x && pp.x <= x1 + 4.0 {
                            let mode = if (pp.x - x0).abs() < 6.0 { 1 } else if (pp.x - x1).abs() < 6.0 { 2 } else { 0 };
                            self.sub_sel = Some(i);
                            self.line_drag = Some(LineDrag::Sub(i, mode, t - ph.t0));
                            self.tool = 2;
                            if resp.clicked() {
                                self.player.seek(ph.t0 + 0.02);
                            }
                            break;
                        }
                    }
                } else if pp.y >= lane_b.top() - 2.0 {
                    for i in (0..self.e.banners.len()).rev() {
                        let bn = &self.e.banners[i];
                        let t0 = (self.e.a + bn.t).min(self.e.b);
                        if x(t0) - 4.0 <= pp.x && pp.x <= x((t0 + bn.d).min(self.e.b)).max(x(t0) + 10.0) + 4.0 {
                            self.e.layer = Some(Layer::Banner(i));
                            self.line_drag = Some(LineDrag::Banner(i, t - t0));
                            self.tool = 3;
                            break;
                        }
                    }
                } else {
                    self.line_drag = Some(if (t - self.e.a).abs() < span { LineDrag::A } else if (t - self.e.b).abs() < span { LineDrag::B } else { LineDrag::Pos });
                }
            }
        }
        if let (Some(d), Some(pp)) = (self.line_drag, resp.interact_pointer_pos()) {
            if resp.dragged() || resp.drag_started() || (resp.clicked() && !matches!(d, LineDrag::Sub(..))) {
                let t = tt(pp.x);
                match d {
                    LineDrag::A => {
                        self.e.a = t.min(self.e.b - 1.0);
                        self.seek_soft(self.e.a);
                    }
                    LineDrag::B => {
                        self.e.b = t.max(self.e.a + 1.0);
                        self.seek_soft(self.e.b - 0.1);
                    }
                    LineDrag::Pos => self.seek_soft(t),
                    LineDrag::Banner(i, off) => {
                        if let Some(bn) = self.e.banners.get_mut(i) {
                            bn.t = (t - off - self.e.a).clamp(0.0, (self.e.b - self.e.a - 0.5).max(0.0));
                            bn.t = (bn.t * 10.0).round() / 10.0;
                        }
                    }
                    LineDrag::Sub(i, mode, off) => {
                        if resp.dragged() {
                            self.drag_sub(i, mode, off, t);
                        }
                    }
                }
            }
        }
        if resp.drag_stopped() || resp.clicked() {
            if let Some(LineDrag::Sub(..)) = self.line_drag {
                self.e.subs.sort_by(|a, b| a.t0.partial_cmp(&b.t0).unwrap());
            }
            self.line_drag = None;
        }
    }

    /// Перемотка при перетаскивании: каждый раз запускается ffmpeg, поэтому не чаще раза в 90 мс.
    fn seek_soft(&mut self, t: f64) {
        if self.last_seek.elapsed().as_millis() >= 90 {
            self.last_seek = std::time::Instant::now();
            self.pending_seek = None;
            self.player.seek(t);
        } else {
            self.pending_seek = Some(t);
        }
    }

    /// Сдвиг или растяжка фразы на шкале времени. Соседние фразы не перекрываются.
    fn drag_sub(&mut self, i: usize, mode: u8, off: f64, t: f64) {
        let n = self.e.subs.len();
        if i >= n {
            return;
        }
        let r2 = |v: f64| (v * 100.0).round() / 100.0;
        let lo = if i > 0 { self.e.subs[i - 1].t1 } else { 0.0 };
        let hi = if i + 1 < n { self.e.subs[i + 1].t0 } else { self.e.dur };
        let ph = &mut self.e.subs[i];
        let len = ph.t1 - ph.t0;
        match mode {
            1 => ph.t0 = r2(t.clamp(lo, ph.t1 - 0.2)),
            2 => ph.t1 = r2(t.clamp(ph.t0 + 0.2, hi)),
            _ => {
                let t0 = (t - off).clamp(lo, (hi - len).max(lo));
                ph.t0 = r2(t0);
                ph.t1 = r2(t0 + len);
            }
        }
    }

    // ---------- инструменты ----------

    fn tool_rects(&mut self, ui: &mut Ui, p: &Pal) {
        ui.horizontal(|ui| {
            if w::button(ui, p, "Добавить рамку", Kind::Accent).clicked() && !self.e.add_rect() {
                self.say("Больше четырёх рамок в вертикальный клип не влезет.");
            }
            if w::button(ui, p, "Убрать рамку", Kind::Soft).clicked() && !self.e.remove_rect() {
                self.say("Выбери дополнительную камеру. Камера и игра остаются всегда.");
            }
        });
        ui.horizontal(|ui| {
            w::label(ui, p, "Рисую:", 13.0, true);
            let names: Vec<String> = self.e.rects.iter().map(|r| r.name.clone()).collect();
            let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
            let mut a = self.e.active;
            if w::seg(ui, p, ("rects", names.len()), &refs, &mut a) {
                self.e.active = a;
            }
        });
        ui.horizontal(|ui| {
            w::label(ui, p, "Доля в клипе", 13.0, true);
            let mut v = self.e.shares()[self.e.active.min(self.e.rects.len() - 1)];
            if w::stepper(ui, p, &mut v, 5.0, 10.0, 90.0, 0, " %") {
                self.e.set_share(self.e.active, v);
            }
            let mut s = v as f32;
            if ui.add(egui::Slider::new(&mut s, 10.0..=90.0).show_value(false)).changed() {
                self.e.set_share(self.e.active, s as f64);
            }
            for q in [30.0, 50.0, 70.0] {
                if w::button(ui, p, &format!("{q:.0}"), Kind::Soft).clicked() {
                    self.e.set_share(self.e.active, q);
                }
            }
        });
        ui.horizontal(|ui| {
            let a = self.e.active.min(self.e.rects.len() - 1);
            let mut free = self.e.rects[a].free;
            if w::check(ui, p, &mut free, "Свободная обрезка этой рамки").on_hover_text("Рамку можно обрезать только по ширине или только по высоте. Она встанет в клип целиком, а пустые края заполнит её же зеркало, сильно размытое.").changed() {
                self.e.rects[a].free = free;
                if !free {
                    self.e.refit();
                }
                if self.need_blur() {
                    self.make_blur();
                }
            }
            w::label(ui, p, "края заполнит размытое зеркало", 12.5, true);
        });
        let hs = self.e.heights(self.e.main_h());
        let parts: Vec<String> = self.e.rects.iter().zip(hs).zip(self.e.shares()).map(|((r, h), s)| format!("{} {s:.0}% ({h} px)", r.name.to_lowercase())).collect();
        let sd = if self.e.has_sdvg() { format!(" {} ещё СДВГ-видео {} px.", if self.e.sdvg_top { "Сверху" } else { "Снизу" }, self.e.sdvg_h) } else { String::new() };
        w::wrap(ui, p, format!("Сверху вниз: {}.{sd} Доля — сколько высоты клипа занимает выбранная рамка. Границу между рамками можно тянуть мышью на окне «Что получится». Там же можно тянуть мышью саму картинку в рамке, а колесом мыши приблизить или отдалить её.", parts.join(", ")), 12.5, true);
    }

    fn tool_texts(&mut self, ui: &mut Ui, p: &Pal) {
        let fonts = paint::available();
        let mut sel_text = match self.e.layer {
            Some(Layer::Text(i)) if i < self.e.texts.len() => Some(i),
            _ => None,
        };
        ui.horizontal(|ui| {
            let r = w::input(ui, p, &mut self.text_input, "текст надписи", ui.available_width() - 110.0);
            if r.changed() {
                if let Some(i) = sel_text {
                    if !self.text_input.trim().is_empty() {
                        self.e.texts[i].text = self.text_input.clone();
                    }
                }
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if w::button_sized(ui, p, "Добавить", Kind::Accent, 100.0).clicked() || enter {
                if self.text_input.trim().is_empty() {
                    self.say("Впиши текст надписи.");
                } else if fonts.is_empty() {
                    self.say("Не нашёл шрифтов Windows.");
                } else {
                    let n = self.e.texts.len();
                    let at = if self.player.now_pos() > self.e.a + 0.3 { ((self.player.now_pos() - self.e.a) * 10.0).round() / 10.0 } else { 0.0 };
                    self.e.texts.push(Text {
                        text: self.text_input.trim().into(),
                        font: if fonts.contains(&self.text_font) { self.text_font.clone() } else { fonts[0].clone() },
                        size: self.text_size,
                        color: paint::COLORS[self.text_color].0.into(),
                        x: 0.5,
                        y: 0.18 + 0.1 * (n % 5) as f64,
                        anim: TEXT_ANIMS[self.text_anim].into(),
                        at: at.min((self.e.span() - 0.5).max(0.0)),
                    });
                    self.e.layer = Some(Layer::Text(n));
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, "Шрифт", 13.0, true);
            if font_picker(ui, p, "tfont", &mut self.text_font, 200.0) {
                if let Some(i) = sel_text {
                    self.e.texts[i].font = self.text_font.clone();
                }
            }
            if let Some(n) = font_buttons(ui, p) {
                self.say(n);
            }
        });
        ui.horizontal(|ui| {
            w::label(ui, p, "Цвет", 13.0, true);
            let names: Vec<&str> = paint::COLORS.iter().map(|c| c.0).collect();
            if w::seg(ui, p, "tcolor", &names, &mut self.text_color) {
                if let Some(i) = sel_text {
                    self.e.texts[i].color = names[self.text_color].into();
                }
            }
        });
        ui.horizontal(|ui| {
            w::label(ui, p, "Размер", 13.0, true);
            if ui.add(egui::Slider::new(&mut self.text_size, 30.0..=180.0).max_decimals(0)).changed() {
                if let Some(i) = sel_text {
                    self.e.texts[i].size = self.text_size;
                }
            }
            if w::button(ui, p, "По центру", Kind::Soft).clicked() {
                if let Some(i) = sel_text {
                    self.e.texts[i].x = 0.5;
                }
            }
            if w::button(ui, p, "Удалить", Kind::Ghost).clicked() {
                if let Some(i) = sel_text {
                    self.e.texts.remove(i);
                    self.e.layer = None;
                    // дальше в этом же кадре строка «Анимация» читала texts[i] — после удаления это вылет
                    sel_text = None;
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, "Анимация", 13.0, true);
            egui::ComboBox::from_id_salt("tanim").selected_text(TEXT_ANIMS[self.text_anim]).width(170.0).show_ui(ui, |ui| {
                for (k, a) in TEXT_ANIMS.iter().enumerate() {
                    if ui.selectable_value(&mut self.text_anim, k, *a).changed() {
                        if let Some(i) = sel_text {
                            self.e.texts[i].anim = a.to_string();
                        }
                    }
                }
            });
            if let Some(i) = sel_text {
                w::label(ui, p, "Появляется на", 13.0, true);
                let span = self.e.span().max(0.5);
                let mut at = self.e.texts[i].at;
                if ui.add(egui::Slider::new(&mut at, 0.0..=(span - 0.2).max(0.1)).suffix(" с").step_by(0.1).max_decimals(1)).changed() {
                    self.e.texts[i].at = at;
                }
                if w::button(ui, p, "Здесь", Kind::Soft).on_hover_text("Надпись появится с того места, где сейчас стоит просмотр").clicked() {
                    self.e.texts[i].at = (self.player.now_pos() - self.e.a).clamp(0.0, (span - 0.2).max(0.0));
                }
                if w::button(ui, p, "Показать", Kind::Soft).on_hover_text("Проиграть клип с момента появления надписи").clicked() {
                    let t = self.e.a + (self.e.texts[i].at - 0.3).max(0.0);
                    self.player.seek(t);
                    if !self.player.playing {
                        self.toggle_play();
                    }
                }
            }
        });
        w::wrap(ui, p, "Надпись двигается мышью прямо на окне «Что получится». Кликни по надписи, чтобы её поменять. Анимацию видно при просмотре и в сохранённом клипе. Свои шрифты: «Добавить шрифт…» или положи файлы в «Папку шрифтов».", 12.5, true);
    }

    fn tool_subs(&mut self, ui: &mut Ui, p: &Pal) {
        ui.horizontal(|ui| {
            if w::button(ui, p, if self.sub_busy { "Остановить" } else { "Распознать речь" }, Kind::Accent).clicked() {
                self.recognize();
            }
            let q: Vec<&str> = subs::MODELS.iter().map(|m| m.0).collect();
            w::seg(ui, p, "subq", &q, &mut self.sub_quality);
            egui::ComboBox::from_id_salt("sublang").selected_text(subs::LANGS[self.sub_lang].0).width(130.0).show_ui(ui, |ui| {
                for (i, l) in subs::LANGS.iter().enumerate() {
                    ui.selectable_value(&mut self.sub_lang, i, l.0);
                }
            });
            w::label(ui, p, "Слов во фразе", 13.0, true);
            let before = self.sub_per;
            egui::ComboBox::from_id_salt("subper").selected_text((self.sub_per + 1).to_string()).width(50.0).show_ui(ui, |ui| {
                for i in 0..5 {
                    ui.selectable_value(&mut self.sub_per, i, (i + 1).to_string());
                }
            });
            if before != self.sub_per {
                self.rechunk();
            }
        });
        ui.label(egui::RichText::new(&self.sub_note.0).font(w::f(12.5)).color(if self.sub_note.1 { p.danger } else { p.muted }));
        // фразы: текст правится прямо в строке
        let pos = self.player.now_pos();
        let mut seek = None;
        let mut remove = None;
        let mut select = None;
        egui::Frame::new().fill(p.card).corner_radius(10).inner_margin(6).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if self.e.subs.is_empty() {
                w::label(ui, p, "Фраз пока нет. Распознай речь или добавь фразу на текущем кадре.", 13.0, true);
            }
            let h = self.sub_list_h;
            egui::ScrollArea::vertical().id_salt("subrows").min_scrolled_height(h).max_height(h).auto_shrink([false, false]).show(ui, |ui| {
                for i in 0..self.e.subs.len() {
                    let playing_now = self.e.subs[i].t0 <= pos && pos < self.e.subs[i].t1;
                    let on = self.sub_sel == Some(i);
                    let fill = if on { p.sel } else if playing_now { p.soft_hover } else if i % 2 == 1 { p.stripe } else { p.card };
                    egui::Frame::new().fill(fill).corner_radius(8).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let ph = &self.e.subs[i];
                            let time = format!("{} – {}", t_fmt(ph.t0), t_fmt(ph.t1));
                            if ui.add(egui::Label::new(egui::RichText::new(time).font(w::f(12.0)).color(p.muted)).sense(Sense::click())).clicked() {
                                select = Some(i);
                                seek = Some(ph.t0 + 0.02);
                            }
                            let wdt = (ui.available_width() - 100.0).max(120.0);
                            let r = ui.add(egui::TextEdit::singleline(&mut self.e.subs[i].text).desired_width(wdt).font(w::f(14.0)).margin(vec2(8.0, 5.0)));
                            if r.gained_focus() {
                                select = Some(i);
                            }
                            if w::button_sized(ui, p, "▸", Kind::Soft, 34.0).on_hover_text("Перейти к фразе").clicked() {
                                select = Some(i);
                                seek = Some(self.e.subs[i].t0 + 0.02);
                            }
                            if w::button_sized(ui, p, "✕", Kind::Ghost, 34.0).on_hover_text("Удалить фразу").clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                }
            });
        });
        // ручка: тянешь вниз — список выше
        let (hr, hresp) = ui.allocate_exact_size(vec2(ui.available_width(), 12.0), Sense::drag());
        let hot = hresp.hovered() || hresp.dragged();
        ui.painter().rect_filled(Rect::from_center_size(hr.center(), vec2(56.0, 4.0)), CornerRadius::same(2), if hot { p.accent } else { p.soft_hover });
        if hot {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        if hresp.dragged() {
            self.sub_list_h = (self.sub_list_h + hresp.drag_delta().y).clamp(120.0, 1200.0);
        }
        if let Some(i) = select {
            self.sub_sel = Some(i);
        }
        if let Some(t) = seek {
            self.player.seek(t);
        }
        if let Some(i) = remove {
            self.e.subs.remove(i);
            self.sub_sel = None;
        }
        ui.horizontal(|ui| {
            if w::button(ui, p, "Добавить фразу на текущем кадре", Kind::Soft).clicked() {
                let pos = self.player.now_pos();
                let next = self.e.subs.iter().map(|x| x.t0).filter(|t| *t > pos).fold(self.e.dur, f64::min);
                let r2 = |v: f64| (v * 100.0).round() / 100.0;
                self.e.subs.push(Phrase { t0: r2(pos), t1: r2((pos + 1.5).min(next).max(pos + 0.3)), text: "текст".into() });
                self.e.subs.sort_by(|a, b| a.t0.partial_cmp(&b.t0).unwrap());
                self.sub_sel = self.e.subs.iter().position(|x| (x.t0 - r2(pos)).abs() < 0.001);
            }
            if let Some(i) = self.sub_sel.filter(|i| *i + 1 < self.e.subs.len()) {
                if w::button(ui, p, "Склеить со следующей", Kind::Soft).clicked() {
                    let nx = self.e.subs.remove(i + 1);
                    let ph = &mut self.e.subs[i];
                    ph.text = format!("{} {}", ph.text, nx.text);
                    ph.t1 = nx.t1;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::button(ui, p, "Убрать все", Kind::Ghost).clicked() {
                    self.e.subs.clear();
                    self.e.words.clear();
                    self.sub_sel = None;
                    self.sub_note = ("Субтитры убраны.".into(), false);
                }
            });
        });
    }

    /// Вид субтитров: шрифт, цвет, размер, анимация. Живёт рядом с роликом, под «Вид клипа»:
    /// меняешь настройку и сразу видишь её на ролике, не листая вниз.
    fn sub_style(&mut self, ui: &mut Ui, p: &Pal) {
        let total = ui.available_width();
        ui.label(egui::RichText::new("Вид субтитров").font(w::fb(13.5)).color(p.muted));
        ui.add_space(2.0);
        egui::Frame::new().fill(p.card).corner_radius(CornerRadius::same(10)).inner_margin(10).show(ui, |ui| {
            let inner = total - 20.0;
            ui.set_width(inner);
            ui.spacing_mut().item_spacing.y = 6.0;
            let lw = 82.0;
            let cw = (inner - lw - 8.0).max(90.0);
            let lab = |ui: &mut Ui, t: &str| {
                let (r, _) = ui.allocate_exact_size(vec2(lw, 28.0), Sense::hover());
                ui.painter().text(r.left_center(), Align2::LEFT_CENTER, t, w::f(13.0), p.muted);
            };
            ui.horizontal(|ui| {
                lab(ui, "Шрифт");
                font_picker(ui, p, "subfont", &mut self.e.sub.font, cw);
            });
            ui.horizontal_wrapped(|ui| {
                lab(ui, "Цвет");
                for c in paint::COLORS {
                    if swatch(ui, p, c.1, self.e.sub.color == c.0, c.0).clicked() {
                        self.e.sub.color = c.0.into();
                    }
                }
            });
            ui.horizontal(|ui| {
                lab(ui, "Размер");
                ui.spacing_mut().slider_width = (cw - 52.0).max(60.0);
                ui.add(egui::Slider::new(&mut self.e.sub.size, 30.0..=140.0).max_decimals(0));
            });
            ui.horizontal(|ui| {
                lab(ui, "Анимация");
                egui::ComboBox::from_id_salt("subanim").selected_text(self.e.sub.anim.clone()).width(cw).show_ui(ui, |ui| {
                    for a in SUB_ANIMS {
                        ui.selectable_value(&mut self.e.sub.anim, a.to_string(), *a);
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                lab(ui, "Подсветка");
                for c in paint::COLORS.iter().filter(|c| c.0 != "Чёрный") {
                    if swatch(ui, p, c.1, self.e.sub.hi == c.0, c.0).clicked() {
                        self.e.sub.hi = c.0.into();
                    }
                }
            });
            w::check(ui, p, &mut self.e.sub.upper, "ЗАГЛАВНЫМИ");
            w::check(ui, p, &mut self.e.sub.plate, "Плашка под текстом");
        });
    }

    fn recognize(&mut self) {
        if self.sub_busy {
            self.sub_stop.store(true, Ordering::SeqCst);
            self.sub_note = ("Останавливаю…".into(), false);
            return;
        }
        self.sub_busy = true;
        let stop = Arc::new(AtomicBool::new(false));
        self.sub_stop = stop.clone();
        let (path, a, b) = (self.e.path.clone(), self.e.a, self.e.b);
        let q = subs::MODELS[self.sub_quality].0.to_string();
        let l = subs::LANGS[self.sub_lang].0.to_string();
        let tx = self.eng.tx.clone();
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let step = move |t: String| {
                let _ = tx2.send(Event::SubsStep(t));
            };
            let r = subs::transcribe(&path, a, b, &q, &l, &stop, &step);
            let _ = tx.send(Event::Subs(r, path));
        });
        self.sub_note = ("Готовлю распознавание…".into(), false);
    }

    fn sel_banner(&self) -> Option<usize> {
        match self.e.layer {
            Some(Layer::Banner(i)) if i < self.e.banners.len() => Some(i),
            _ => None,
        }
    }

    fn tool_banner(&mut self, ui: &mut Ui, p: &Pal) {
        ui.horizontal(|ui| {
            let names = if self.banner_files.is_empty() { vec!["в папке пусто".to_string()] } else { self.banner_files.clone() };
            egui::ComboBox::from_id_salt("bfile").selected_text(names.get(self.banner_pick).cloned().unwrap_or_default()).width(220.0).show_ui(ui, |ui| {
                for (i, n) in names.iter().enumerate() {
                    ui.selectable_value(&mut self.banner_pick, i, n);
                }
            });
            if w::button(ui, p, "Вшить", Kind::Accent).clicked() {
                self.add_banner();
            }
            if w::button(ui, p, "Добавить картинку…", Kind::Soft).on_hover_text("Выбрать картинку или видео на компьютере и сразу вшить в клип").clicked() {
                self.pick_picture();
            }
            if w::button(ui, p, "Открыть папку", Kind::Soft).clicked() {
                crate::app::open_path(&folder(&self.store, "баннеры").to_string_lossy());
            }
        });
        ui.horizontal(|ui| {
            w::label(ui, p, "Настраиваю", 13.0, true);
            let cur = self.sel_banner();
            let label = cur.map(|i| format!("{}. {}", i + 1, Path::new(&self.e.banners[i].path).file_name().unwrap_or_default().to_string_lossy())).unwrap_or("следующий баннер".into());
            egui::ComboBox::from_id_salt("bpick").selected_text(label).width(300.0).show_ui(ui, |ui| {
                if ui.selectable_label(cur.is_none(), "следующий баннер").clicked() {
                    self.e.layer = None;
                }
                for i in 0..self.e.banners.len() {
                    let n = format!("{}. {}", i + 1, Path::new(&self.e.banners[i].path).file_name().unwrap_or_default().to_string_lossy());
                    if ui.selectable_label(cur == Some(i), n).clicked() {
                        self.e.layer = Some(Layer::Banner(i));
                    }
                }
            });
        });
        let span = (self.e.span() - 0.5).max(0.0);
        let idx = self.sel_banner();
        let mut bn = idx.map(|i| self.e.banners[i].clone()).unwrap_or(self.bn_next.clone());
        let mut changed = false;
        ui.horizontal(|ui| {
            w::label(ui, p, "Размер", 13.0, true);
            let mut v = bn.w * 100.0;
            if w::stepper(ui, p, &mut v, 5.0, 5.0, 100.0, 0, " %") {
                bn.w = v / 100.0;
                changed = true;
            }
            let mut s = (bn.w * 100.0) as f32;
            if ui.add(egui::Slider::new(&mut s, 5.0..=100.0).show_value(false)).changed() {
                bn.w = s as f64 / 100.0;
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            w::label(ui, p, "Появится на", 13.0, true);
            if w::stepper(ui, p, &mut bn.t, 0.5, 0.0, span.max(0.5), 1, " с") {
                changed = true;
            }
            if w::button(ui, p, "Там, где сейчас кадр", Kind::Soft).clicked() {
                bn.t = ((self.player.now_pos() - self.e.a).clamp(0.0, span) * 10.0).round() / 10.0;
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            w::label(ui, p, "Длится", 13.0, true);
            if w::stepper(ui, p, &mut bn.d, 0.5, 0.5, bn.max.max(0.5), 1, " с") {
                changed = true;
            }
            w::label(ui, p, if idx.is_none() { "у видео-баннера: до конца его ролика".to_string() } else if bn.video { format!("в ролике баннера {:.1} с", bn.max) } else { "картинка, до 60 с".into() }, 12.5, true);
        });
        ui.horizontal(|ui| {
            w::label(ui, p, "Анимация", 13.0, true);
            egui::ComboBox::from_id_salt("banim").selected_text(bn.anim.clone()).width(170.0).show_ui(ui, |ui| {
                for a in edit::BANNER_ANIMS {
                    if ui.selectable_label(bn.anim == *a, *a).clicked() && bn.anim != *a {
                        bn.anim = a.to_string();
                        changed = true;
                    }
                }
            });
            if let Some(i) = idx {
                if w::button(ui, p, "Показать", Kind::Soft).on_hover_text("Проиграть клип с момента появления баннера").clicked() {
                    let t = self.e.a + (self.e.banners[i].t - 0.3).max(0.0);
                    self.player.seek(t);
                    if !self.player.playing {
                        self.toggle_play();
                    }
                }
            }
        });
        ui.horizontal(|ui| {
            w::label(ui, p, "Уход", 13.0, true);
            egui::ComboBox::from_id_salt("bout").selected_text(bn.out.clone()).width(190.0).show_ui(ui, |ui| {
                for a in edit::BANNER_OUTS {
                    if ui.selectable_label(bn.out == *a, *a).clicked() && bn.out != *a {
                        bn.out = a.to_string();
                        changed = true;
                    }
                }
            });
            w::label(ui, p, "как баннер уходит в конце", 12.5, true);
        });
        if idx.is_none() || bn.video {
            ui.horizontal(|ui| {
                w::label(ui, p, "Звук баннера", 13.0, true);
                if idx.is_some() && !bn.sound {
                    w::label(ui, p, "в этом ролике нет звука", 12.5, true);
                } else {
                    let mut v = (bn.vol * 100.0).round() as f64;
                    if w::stepper(ui, p, &mut v, 10.0, 0.0, 200.0, 0, " %") {
                        bn.vol = (v / 100.0) as f32;
                        changed = true;
                    }
                    let mut sl = bn.vol * 100.0;
                    if ui.add(egui::Slider::new(&mut sl, 0.0..=200.0).show_value(false)).changed() {
                        bn.vol = (sl / 5.0).round() * 5.0 / 100.0;
                        changed = true;
                    }
                    w::label(ui, p, if idx.is_none() { "для видео-баннеров" } else { "слышно в сохранённом клипе" }, 12.5, true);
                }
            });
        }
        ui.horizontal(|ui| {
            if w::check(ui, p, &mut bn.pause, "Останавливать видео, пока идёт баннер").changed() {
                changed = true;
            }
            if bn.pause && w::check(ui, p, &mut bn.blur, "и размывать фон").on_hover_text("Пока клип стоит ради баннера, кадр под баннером размыт").changed() {
                changed = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::button(ui, p, "Удалить", Kind::Ghost).clicked() {
                    if let Some(i) = idx {
                        self.e.banners.remove(i);
                        self.e.layer = None;
                        changed = false;
                    }
                }
                if w::button(ui, p, "По центру", Kind::Soft).clicked() {
                    bn.x = 0.5;
                    changed = true;
                }
            });
        });
        if changed {
            let blur_now = bn.pause && bn.blur;
            match idx {
                Some(i) if i < self.e.banners.len() => self.e.banners[i] = bn,
                None => self.bn_next = bn,
                _ => {}
            }
            if blur_now {
                self.make_blur();
            }
        }
        w::wrap(ui, p, "«Добавить картинку…» — выбрать картинку (png, jpg, webp) или видео на компьютере, она сразу встанет в клип. Ещё можно положить файлы в папку «баннеры», выбрать и нажать «Вшить». У каждого баннера своя анимация появления и ухода. У видео-баннера со звуком есть своя громкость: она слышна в сохранённом клипе, в окне просмотра баннер идёт без звука. На окне «Что получится» баннер двигается мышью, а за уголок меняется размер. Полоску под шкалой времени можно таскать: это момент, когда баннер появится. С галочкой клип замирает на этом кадре, пока идёт баннер, и становится длиннее на время баннера.", 12.5, true);
    }

    /// «Добавить картинку…»: файл с компьютера копируется в папку «баннеры» и сразу вшивается.
    fn pick_picture(&mut self) {
        let Some(f) = rfd::FileDialog::new().add_filter("Картинки и видео", &[edit::IMG_EXT, edit::VID_EXT].concat()).add_filter("Картинки", edit::IMG_EXT).pick_file() else {
            return;
        };
        let dir = folder(&self.store, "баннеры");
        let _ = std::fs::create_dir_all(&dir);
        let name = f.file_name().unwrap_or_default().to_string_lossy().to_string();
        let dst = dir.join(&name);
        if dst != f && std::fs::copy(&f, &dst).is_err() {
            self.say("Не получилось скопировать файл в папку «баннеры».");
            return;
        }
        self.refresh_assets();
        if let Some(i) = self.banner_files.iter().position(|n| *n == name) {
            self.banner_pick = i;
            self.add_banner();
            self.say("Картинка вшита. Двигай её мышью на «Что получится», уголок меняет размер.");
        }
    }

    fn add_banner(&mut self) {
        let Some(name) = self.banner_files.get(self.banner_pick).cloned() else {
            self.say("Положи видео или картинку в папку «баннеры» (кнопка «Открыть папку»), потом нажми «Вшить».");
            return;
        };
        let path = folder(&self.store, "баннеры").join(&name).to_string_lossy().to_string();
        let video = edit::VID_EXT.iter().any(|x| name.to_lowercase().ends_with(x));
        let d = if video { crate::ff::media_duration(&path) } else { 60.0 };
        if video && d <= 0.0 {
            self.say("Не получилось прочитать это видео.");
            return;
        }
        let Some(img) = Self::banner_image(&path) else {
            self.say("Не получилось открыть этот баннер.");
            return;
        };
        let mx = d.min(60.0);
        let n = &self.bn_next;
        let span = (self.e.span() - 0.5).max(0.0);
        let banner_path = path.clone();
        self.e.banners.push(Banner {
            path,
            x: 0.5,
            y: 0.78,
            w: n.w,
            t: n.t.min(span),
            max: mx,
            d: if video { mx } else { n.d.min(mx) },
            video,
            pause: n.pause,
            aspect: img.width() as f64 / img.height().max(1) as f64,
            anim: n.anim.clone(),
            out: n.out.clone(),
            vol: n.vol,
            sound: video && crate::ff::probe(&banner_path).2,
            blur: n.blur,
        });
        self.e.layer = Some(Layer::Banner(self.e.banners.len() - 1));
    }

    fn tool_sdvg(&mut self, ui: &mut Ui, p: &Pal) {
        ui.horizontal(|ui| {
            w::label(ui, p, "СДВГ-видео", 14.0, false);
            let mut on = self.e.sdvg;
            if w::toggle(ui, p, &mut on).changed() {
                if on && self.e.stock.is_none() {
                    self.refresh_assets();
                }
                if on && self.e.stock.is_none() {
                    self.say("Сначала скачай сток или добавь свой файл.");
                } else {
                    if on && self.e.mode == "frame" {
                        self.say("В виде «Как в рамке» СДВГ-видео не добавляется: выбери другой вид клипа.");
                    }
                    self.e.sdvg = on;
                    self.e.refit();
                }
            }
            let cur = self.e.stock.as_ref().and_then(|s| Path::new(s).file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or("стоков нет".into());
            let mut pick = None;
            egui::ComboBox::from_id_salt("stock").selected_text(cur).width(220.0).show_ui(ui, |ui| {
                for f in &self.stock_files {
                    if ui.selectable_label(false, f).clicked() {
                        pick = Some(f.clone());
                    }
                }
            });
            if let Some(f) = pick {
                self.pick_stock(&f);
            }
        });
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("stockdl").selected_text(extra::STOCK_QUERIES[self.stock_dl].0).width(190.0).show_ui(ui, |ui| {
                for (i, s) in extra::STOCK_QUERIES.iter().enumerate() {
                    ui.selectable_value(&mut self.stock_dl, i, s.0);
                }
            });
            if w::button(ui, p, if self.stock_busy { "Скачиваю…" } else { "Скачать сток" }, Kind::Accent).clicked() && !self.stock_busy {
                self.stock_busy = true;
                let name = extra::STOCK_QUERIES[self.stock_dl].0.to_string();
                self.say(format!("Скачиваю сток «{name}»… Это займёт минуту-две."));
                let (dir, eng) = (folder(&self.store, "стоки"), self.eng.clone());
                std::thread::spawn(move || {
                    let stop = AtomicBool::new(false);
                    let e2 = eng.clone();
                    let r = extra::ensure_ytdlp(&|t| e2.emit(Event::Say(t))).and_then(|_| extra::stock_download(&name, &dir, &stop, |f| eng.emit(Event::Say(format!("Скачиваю сток «{name}»… {:.0}%", f * 100.0)))));
                    eng.emit(Event::Stock(r));
                });
            }
            if w::button(ui, p, if self.stock_busy { "Качаю набор…" } else { "Скачать набор" }, Kind::Soft).on_hover_text("По одному ролику каждой темы, по три сразу").clicked() && !self.stock_busy {
                self.stock_busy = true;
                self.say("Качаю набор стоков: по ролику каждой темы, по три сразу…");
                let (dir, eng) = (folder(&self.store, "стоки"), self.eng.clone());
                std::thread::spawn(move || {
                    let e2 = eng.clone();
                    if let Err(e) = extra::ensure_ytdlp(&|t| e2.emit(Event::Say(t))) {
                        eng.emit(Event::Stock(Err(e)));
                        return;
                    }
                    let names: Vec<String> = extra::STOCK_QUERIES.iter().map(|s| s.0.to_string()).collect();
                    let done = std::sync::atomic::AtomicUsize::new(0);
                    let total = names.len();
                    let res = extra::par_map(&names, 3, |name| {
                        let stop = AtomicBool::new(false);
                        let r = extra::stock_download(name, &dir, &stop, |_| {});
                        let k = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                        eng.emit(Event::Say(format!("Набор стоков: готово {k} из {total}")));
                        r
                    });
                    let ok = res.iter().filter(|r| r.is_ok()).count();
                    let last = res.into_iter().rev().find(|r| r.is_ok()).unwrap_or(Err(format!("ни один сток не скачался")));
                    eng.emit(Event::Say(format!("Набор стоков скачан: {ok} из {total}")));
                    eng.emit(Event::Stock(last));
                });
            }
            if w::button(ui, p, "Свой файл", Kind::Soft).clicked() {
                if let Some(f) = rfd::FileDialog::new().add_filter("Видео", edit::VID_EXT).pick_file() {
                    let dst = folder(&self.store, "стоки").join(f.file_name().unwrap_or_default());
                    if f != dst {
                        let _ = std::fs::copy(&f, &dst);
                    }
                    self.refresh_assets();
                    self.pick_stock(&dst.file_name().unwrap_or_default().to_string_lossy());
                    self.say("Файл добавлен в стоки.");
                }
            }
            if w::button(ui, p, "Папка", Kind::Soft).clicked() {
                crate::app::open_path(&folder(&self.store, "стоки").to_string_lossy());
            }
        });
        ui.horizontal(|ui| {
            w::label(ui, p, "Где", 13.0, true);
            let mut i = self.e.sdvg_top as usize;
            if w::seg(ui, p, "sdvgpos", &["Снизу", "Сверху"], &mut i) {
                self.e.sdvg_top = i == 1;
                self.e.refit();
            }
            w::label(ui, p, "Высота", 13.0, true);
            let mut h = self.e.sdvg_h as f32 * 100.0 / 1920.0;
            if ui.add(egui::Slider::new(&mut h, 25.0..=50.0).suffix("%").max_decimals(0)).changed() {
                self.e.sdvg_h = edit::even(1920.0 * h as f64 / 100.0);
                self.e.refit();
            }
            if w::button(ui, p, "По центру", Kind::Soft).clicked() {
                self.e.sdvg_pan = [0.5, 0.5];
            }
        });
        w::wrap(ui, p, "Снизу или сверху клипа идёт залипательное видео (паркур в Minecraft, чистка ковров и т. п.). Его можно двигать мышью в окне «Что получится»: тяни, чтобы выбрать, какая часть стока видна, а если перетащить на другую половину клипа, оно переедет наверх или вниз. Сток крутится по кругу, звук остаётся от стрима. «Скачать сток» берёт ролик без авторских прав с YouTube (первые 4 минуты, за 15–45 секунд), каждый раз новый. «Скачать набор» качает по ролику каждой темы, три сразу.", 12.5, true);
    }

    // ---------- «Что получится» ----------

    fn right(&mut self, ui: &mut Ui, p: &Pal) {
        w::title(ui, p, "Что получится", 15.0);
        let (ow, oh) = self.e.out_size();
        let maxw = ui.available_width();
        let maxh = (ui.available_height() - 200.0).max(240.0);
        let k = (maxw / ow as f32).min(maxh / oh as f32);
        let (rw, rh) = (ow as f32 * k, oh as f32 * k);
        let (cell, resp) = ui.allocate_exact_size(vec2(maxw, rh), Sense::click_and_drag());
        let r = Rect::from_min_size(pos2(cell.left() + (maxw - rw) / 2.0, cell.top()), vec2(rw, rh));
        self.result_view(ui, p, r, &resp);
        ui.add_space(8.0);
        w::label(ui, p, "Описание: название и хештеги", 12.5, true);
        let dr = ui.add(egui::TextEdit::multiline(&mut self.desc).desired_rows(3).desired_width(f32::INFINITY).font(w::f(13.0)));
        if dr.lost_focus() {
            self.save_desc();
        }
        ui.horizontal(|ui| {
            if w::button(ui, p, "Скопировать", Kind::Soft).clicked() {
                ui.ctx().copy_text(self.desc.trim().to_string());
                self.save_desc();
                self.say("Описание скопировано.");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::button(ui, p, if self.exporting { "Сохраняю…" } else { "Сохранить клип" }, Kind::Accent).clicked() && !self.exporting {
                    self.export();
                }
            });
        });
        if w::button_sized(ui, p, "Показать в папке сохранённый клип", Kind::Soft, ui.available_width()).clicked() {
            match self.last_saved.clone().filter(|f| Path::new(f).exists()) {
                Some(f) => crate::app::reveal(&f),
                None => {
                    let root = self.store.lock().unwrap().cfg.edited_root();
                    let _ = std::fs::create_dir_all(&root);
                    crate::app::open_path(&root.to_string_lossy());
                    self.say("Здесь пока ничего не сохраняли в этот раз, открыл папку «Отредактированные».");
                }
            }
        }
    }

    fn save_desc(&mut self) {
        if let Some(c) = &mut self.clip {
            c.desc = self.desc.trim().to_string();
            let mut s = self.store.lock().unwrap();
            if let Some(x) = s.clips.iter_mut().find(|x| x.id == c.id) {
                x.desc = c.desc.clone();
            }
            s.save();
        }
    }

    fn result_view(&mut self, ui: &mut Ui, p: &Pal, r: Rect, resp: &egui::Response) {
        let pnt = ui.painter_at(r);
        pnt.rect_filled(r, CornerRadius::same(8), Color32::BLACK);
        let (w, h) = (r.width(), r.height());
        let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let at = |q: [f32; 4]| Rect::from_min_max(pos2(r.left() + q[0], r.top() + q[1]), pos2(r.left() + q[2], r.top() + q[3]));
        for (dst, src) in self.e.regions(w, h) {
            let d = at(dst);
            match src {
                Src::Frame(uv) => {
                    if let Some(t) = &self.frame_tex {
                        pnt.image(t.id(), d, Rect::from_min_max(pos2(uv[0], uv[1]), pos2(uv[2], uv[3])), Color32::WHITE);
                    }
                }
                Src::Mirror(uv) => {
                    if let Some(t) = &self.blur_tex {
                        // размытое зеркало области: часть маленькой размытой картинки, растянутая как обложка и отражённая
                        let (pw, ph) = ((uv[2] - uv[0]) * self.e.size.0 as f32, (uv[3] - uv[1]) * self.e.size.1 as f32);
                        let kk = (d.width() / pw.max(1.0)).max(d.height() / ph.max(1.0));
                        let (vw, vh) = (d.width() / kk / pw.max(1.0), d.height() / kk / ph.max(1.0));
                        let (cx, cy) = ((uv[0] + uv[2]) / 2.0, (uv[1] + uv[3]) / 2.0);
                        let (hw, hh) = ((uv[2] - uv[0]) * vw / 2.0, (uv[3] - uv[1]) * vh / 2.0);
                        pnt.image(t.id(), d, Rect::from_min_max(pos2(cx + hw, cy - hh), pos2(cx - hw, cy + hh)), Color32::WHITE);
                    }
                }
                Src::Blur => {
                    if let Some(t) = &self.blur_tex {
                        // размытый фон растягивается как обложка
                        let (bw, bh) = (45.0, 80.0);
                        let kk = (d.width() / bw).max(d.height() / bh);
                        let (vw, vh) = (d.width() / kk / bw, d.height() / kk / bh);
                        pnt.image(t.id(), d, Rect::from_min_max(pos2((1.0 - vw) / 2.0, (1.0 - vh) / 2.0), pos2((1.0 + vw) / 2.0, (1.0 + vh) / 2.0)), Color32::WHITE);
                    }
                }
                Src::Stock(uv) => {
                    if let Some(t) = &self.stock_tex {
                        pnt.image(t.id(), d, Rect::from_min_max(pos2(uv[0], uv[1]), pos2(uv[2], uv[3])), Color32::WHITE);
                    }
                }
                Src::Black => {}
            }
        }
        if self.e.has_sdvg() && self.e.layer == Some(Layer::Sdvg) {
            let (y0, y1) = self.e.sdvg_box(h);
            pnt.rect_stroke(Rect::from_min_max(pos2(r.left(), r.top() + y0), pos2(r.right(), r.top() + y1)), 0.0, Stroke::new(2.0, p.accent), StrokeKind::Inside);
        }
        if self.e.mode == "split" {
            for (yb, _, _) in self.split_edges(h) {
                let hot = resp.hover_pos().is_some_and(|hp| (hp.y - r.top() - yb).abs() < 7.0);
                if hot {
                    pnt.line_segment([pos2(r.left(), r.top() + yb), pos2(r.right(), r.top() + yb)], Stroke::new(2.0, p.accent));
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                }
            }
        }
        let pos = self.player.now_pos();
        let rel = pos - self.e.a;
        let playing = self.player.playing;
        let (ow, _) = self.e.out_size();
        // пока клип стоит ради баннера с размытием, кадр под баннером размыт
        if self.e.banners.iter().any(|b| b.pause && b.blur && b.t <= rel && rel <= b.t + b.d) {
            if let Some(t) = &self.blur_tex {
                pnt.image(t.id(), r, full, Color32::WHITE);
            }
        }
        // баннеры
        let mut boxes: Vec<(Layer, Rect)> = vec![];
        for i in 0..self.e.banners.len() {
            let bn = self.e.banners[i].clone();
            let show = (bn.t <= rel && rel <= bn.t + bn.d) || self.e.layer == Some(Layer::Banner(i)) || !playing;
            let bw = bn.w as f32 * w;
            let bh = bw / bn.aspect.max(0.01) as f32;
            let c = pos2(r.left() + bn.x as f32 * w, r.top() + bn.y as f32 * h);
            let br = Rect::from_center_size(c, vec2(bw, bh));
            boxes.push((Layer::Banner(i), br));
            if !show {
                continue;
            }
            let key = format!("banner:{}", bn.path);
            let path = bn.path.clone();
            if let Some((id, _)) = self.tex(&key, || Self::banner_image(&path)) {
                // появление во время игры выбранной анимацией, как в сохранённом клипе
                let mut br2 = br;
                let mut alpha = 1.0f32;
                if playing && rel >= bn.t && rel <= bn.t + bn.d {
                    let (dx, dy, a, s) = edit::banner_at(&bn.anim, &bn.out, rel - bn.t, bn.t + bn.d - rel);
                    let ex = if dx > 0.0 { (r.right() - br.left()) * dx as f32 } else { 0.0 };
                    let ey = if dy > 0.0 { (r.bottom() - br.top()) * dy as f32 } else { (br.bottom() - r.top()) * dy as f32 };
                    br2 = Rect::from_center_size(br.center() + vec2(ex, ey), br.size() * s as f32);
                    alpha = a as f32;
                }
                let pnt = pnt.with_clip_rect(r);
                pnt.image(id, br2, full, Color32::WHITE.gamma_multiply(alpha));
            }
        }
        // надписи
        for i in 0..self.e.texts.len() {
            let t = self.e.texts[i].clone();
            // во время просмотра — как в клипе, с анимацией; на паузе надпись видна целиком, чтобы её двигать
            let st = if playing { t.state(rel - t.at) } else { Some(edit::TextSt::REST) };
            let Some(st) = st else { continue };
            let key = format!("text:{}:{}:{}:{}:{}:{}", t.text, t.font, t.size, t.color, ow, st.chars);
            if let Some((id, sz)) = tex_in(&self.ctx, &mut self.textures, &key, || self.e.text_image_n(&t, ow, st.chars)) {
                let k = w / ow as f32;
                let c = pos2(r.left() + (t.x as f32 + st.dx) * w, r.top() + (t.y as f32 + st.dy) * h);
                let full_r = Rect::from_center_size(pos2(r.left() + t.x as f32 * w, r.top() + t.y as f32 * h), vec2(sz[0] as f32 * k, sz[1] as f32 * k));
                let tr = Rect::from_center_size(c, vec2(sz[0] as f32 * k * st.scale, sz[1] as f32 * k * st.scale));
                pnt.image(id, tr, full, Color32::from_white_alpha((st.alpha.clamp(0.0, 1.0) * 255.0) as u8));
                boxes.push((Layer::Text(i), full_r.shrink(6.0 * k.max(0.3))));
            }
        }
        // субтитры
        if let Some(ph) = self.e.sub_at(pos).cloned() {
            let moving = playing || edit::sub_words_anim(&self.e.sub.anim);
            let st = self.e.sub_state(&ph, if moving { Some(pos - ph.t0) } else { None });
            let sw = (w * 2.0).min(1080.0).max(200.0) as u32;
            let s = &self.e.sub;
            let key = format!("sub:{}:{}:{}:{}:{}:{}:{}:{}:{:?}:{sw}", ph.text, s.font, s.size, s.color, s.upper, s.hi, s.plate, s.anim, st.key());
            if let Some((id, sz)) = tex_in(&self.ctx, &mut self.textures, &key, || Some(self.e.sub_image(&ph, sw, st))) {
                let k = w / sw as f32;
                let shh = sz[1] as f32 * k;
                let y = (self.e.sub.y as f32 * h - shh / 2.0).clamp(0.0, (h - shh).max(0.0));
                let sr = Rect::from_min_size(pos2(r.left(), r.top() + y), vec2(w, shh));
                pnt.image(id, sr, full, Color32::WHITE);
                boxes.push((Layer::Subs, sr.shrink2(vec2(w * 0.1, shh * 0.25))));
            }
        }
        // рамка выбранного слоя и уголки баннера
        if !playing {
            if let Some(l) = self.e.layer {
                if let Some((_, b)) = boxes.iter().find(|x| x.0 == l) {
                    pnt.rect_stroke(b.expand(3.0), CornerRadius::same(3), Stroke::new(1.5, p.accent), StrokeKind::Outside);
                    if matches!(l, Layer::Banner(_)) {
                        for q in [b.left_top(), b.right_top(), b.left_bottom(), b.right_bottom()] {
                            pnt.rect_filled(Rect::from_center_size(q, vec2(9.0, 9.0)), CornerRadius::same(2), p.accent);
                        }
                    }
                }
            }
        }
        // мышь
        let fx = |pp: Pos2| [((pp.x - r.left()) / w) as f64, ((pp.y - r.top()) / h) as f64];
        if resp.drag_started() || resp.clicked() {
            if let Some(pp) = resp.interact_pointer_pos() {
                self.out_drag = None;
                self.div_drag = None;
                let mut resize = false;
                if let Some(Layer::Banner(i)) = self.e.layer {
                    if let Some((_, b)) = boxes.iter().find(|x| x.0 == Layer::Banner(i)) {
                        resize = [b.left_top(), b.right_top(), b.left_bottom(), b.right_bottom()].iter().any(|q| (q.x - pp.x).abs() <= 9.0 && (q.y - pp.y).abs() <= 9.0);
                    }
                }
                if !resize {
                    let hit = boxes.iter().rev().find(|(_, b)| b.expand(6.0).contains(pp)).map(|x| x.0);
                    if hit.is_none() && self.e.mode == "split" {
                        if let Some(j) = self.split_edges(h).iter().position(|(yb, _, _)| (pp.y - r.top() - yb).abs() <= 7.0) {
                            self.div_drag = Some(j);
                            self.e.layer = None;
                            self.tool = 0;
                        }
                    }
                    if self.div_drag.is_none() {
                        let mut hit = hit;
                        if hit.is_none() && self.e.has_sdvg() {
                            let (y0, y1) = self.e.sdvg_box(h);
                            if pp.y >= r.top() + y0 && pp.y <= r.top() + y1 {
                                hit = Some(Layer::Sdvg);
                            }
                        }
                        self.e.layer = hit;
                        self.foot_drag = None;
                        if hit.is_none() {
                            // мимо надписей и баннеров: тянем саму картинку в рамке
                            if let Some((i, dst, src)) = self.e.footage_at(w, h, pp.x - r.left(), pp.y - r.top()) {
                                self.foot_drag = Some((i, src, dst));
                                if self.e.mode == "split" {
                                    self.e.active = i;
                                }
                            }
                        }
                        match hit {
                            Some(Layer::Text(i)) => {
                                let t = &self.e.texts[i];
                                self.text_input = t.text.clone();
                                self.text_font = t.font.clone();
                                self.text_size = t.size;
                                self.text_color = paint::COLORS.iter().position(|c| c.0 == t.color).unwrap_or(0);
                                self.text_anim = TEXT_ANIMS.iter().position(|a| *a == t.anim).unwrap_or(0);
                                self.tool = 1;
                            }
                            Some(Layer::Banner(_)) => self.tool = 3,
                            Some(Layer::Subs) => self.tool = 2,
                            Some(Layer::Sdvg) => self.tool = 4,
                            None => {}
                        }
                    }
                }
                self.out_drag = Some((pp, self.e.sdvg_pan, resize));
            }
        }
        if resp.dragged() {
            if let (Some(pp), Some((start, pan0, resize))) = (resp.interact_pointer_pos(), self.out_drag) {
                let [x, y] = fx(pp);
                if let Some(j) = self.div_drag {
                    let edges = self.split_edges(h);
                    if let Some(&(_, ytop, pair)) = edges.get(j) {
                        let sh = self.e.shares();
                        let both = sh[j] + sh[j + 1];
                        let top = (((pp.y - r.top() - ytop) / pair.max(1.0)) as f64 * both).round().clamp(10.0, both - 10.0);
                        self.e.rects[j].weight = top;
                        self.e.rects[j + 1].weight = both - top;
                        for (kk, rr) in self.e.rects.iter_mut().enumerate() {
                            if kk != j && kk != j + 1 {
                                rr.weight = sh[kk];
                            }
                        }
                        self.e.refit();
                    }
                } else if let (Some((i, src, dst)), None) = (self.foot_drag, self.e.layer) {
                    self.e.move_footage(i, src, dst, pp.x - start.x, pp.y - start.y);
                } else {
                    match self.e.layer {
                        Some(Layer::Text(i)) => {
                            self.e.texts[i].x = x.clamp(0.0, 1.0);
                            self.e.texts[i].y = y.clamp(0.0, 1.0);
                        }
                        Some(Layer::Banner(i)) if resize => {
                            let bx = self.e.banners[i].x;
                            self.e.banners[i].w = ((2.0 * (x - bx).abs()) * 100.0).round().clamp(5.0, 100.0) / 100.0;
                        }
                        Some(Layer::Banner(i)) => {
                            self.e.banners[i].x = x.clamp(0.0, 1.0);
                            self.e.banners[i].y = y.clamp(0.0, 1.0);
                        }
                        Some(Layer::Subs) => self.e.sub.y = y.clamp(0.04, 0.96),
                        Some(Layer::Sdvg) => {
                            let top_now = pp.y - r.top() < h / 2.0;
                            if top_now != self.e.sdvg_top && ((pp.y - r.top()) - h / 2.0).abs() > h * 0.1 {
                                self.e.sdvg_top = top_now;
                                self.e.refit();
                                self.out_drag = Some((pp, self.e.sdvg_pan, false));
                            } else {
                                let (y0, y1) = self.e.sdvg_box(h);
                                let sh = (y1 - y0).max(1.0);
                                self.e.sdvg_pan = [(pan0[0] - ((pp.x - start.x) / w) as f64).clamp(0.0, 1.0), (pan0[1] - ((pp.y - start.y) / sh) as f64).clamp(0.0, 1.0)];
                            }
                        }
                        None => {}
                    }
                }
            }
        }
        if resp.drag_stopped() {
            self.out_drag = None;
            self.div_drag = None;
            self.foot_drag = None;
        }
        if resp.hovered() && self.div_drag.is_none() {
            if let Some(hp) = resp.hover_pos() {
                let on_layer = boxes.iter().any(|(_, b)| b.contains(hp));
                let foot = if on_layer { None } else { self.e.footage_at(w, h, hp.x - r.left(), hp.y - r.top()) };
                if on_layer || foot.is_some() || self.foot_drag.is_some() {
                    ui.ctx().set_cursor_icon(if resp.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
                }
                // колесо над картинкой в рамке: ближе или дальше
                let wheel: f32 = ui.input(|i| i.raw.events.iter().filter_map(|e| if let egui::Event::MouseWheel { delta, .. } = e { Some(delta.y) } else { None }).sum());
                if let (Some((i, _, _)), true) = (foot, wheel.abs() > 0.5) {
                    if self.e.zoom_footage(i, if wheel > 0.0 { 0.92 } else { 1.0 / 0.92 }) && self.e.mode == "split" {
                        self.e.active = i;
                    }
                }
            }
        }
    }

    /// Границы между рамками на результате высотой h: (y границы, y верха верхней рамки, высота пары).
    fn split_edges(&self, h: f32) -> Vec<(f32, f32, f32)> {
        let (mut top, mut mh) = (0.0, h);
        if self.e.has_sdvg() {
            let (y0, y1) = self.e.sdvg_box(h);
            mh = h - (y1 - y0);
            top = if self.e.sdvg_top { y1 } else { 0.0 };
        }
        let hs = self.e.heights(1920);
        let total: u32 = hs.iter().sum();
        let px: Vec<f32> = hs.iter().map(|x| mh * *x as f32 / total as f32).collect();
        let mut out = vec![];
        let mut y = top;
        for j in 0..px.len().saturating_sub(1) {
            out.push((y + px[j], y, px[j] + px[j + 1]));
            y += px[j];
        }
        out
    }

    // ---------- сохранение ----------

    fn export(&mut self) {
        let Some(clip) = self.clip.clone() else { return };
        self.player.stop();
        self.save_desc();
        let root = self.store.lock().unwrap().cfg.edited_root();
        let dir = root.join(store::safe_name(&clip.login));
        let _ = std::fs::create_dir_all(&dir);
        let first = clip.files.first().cloned().unwrap_or_else(|| self.e.path.clone());
        let stem = Path::new(&first).file_stem().map(|s| s.to_string_lossy().replace("_9x16", "")).unwrap_or("clip".into());
        let mut n = 1;
        while dir.join(format!("{stem}_edit{n}.mp4")).exists() {
            n += 1;
        }
        let out = dir.join(format!("{stem}_edit{n}.mp4"));
        let e = self.e.clone();
        let desc = self.desc.trim().to_string();
        let tx = self.eng.tx.clone();
        self.exporting = true;
        self.say("Сохраняю клип…");
        std::thread::spawn(move || {
            let r = e.export(&out).map(|dur| {
                let _ = std::fs::write(out.with_extension("txt"), &desc);
                let mut rest = serde_json::Map::new();
                if clip.is_movie() {
                    rest.insert("movie".into(), true.into());
                } else if clip.home() == "YouTube" {
                    rest.insert("home".into(), "YouTube".into());
                }
                Clip {
                    files: vec![out.to_string_lossy().to_string()],
                    src: clip.src.clone(),
                    desc: desc.clone(),
                    login: clip.login.clone(),
                    source: "Редактор".into(),
                    title: format!("{} · правка", clip.title),
                    duration: dur.round(),
                    score: clip.score,
                    why: clip.why.clone(),
                    url: clip.url.clone(),
                    rest,
                    ..Default::default()
                }
            });
            let _ = tx.send(Event::Edited(r));
        });
    }

    // ---------- для проверки ----------

    pub fn preset_test(&mut self) -> String {
        self.presets.put(self.e.to_preset("Вебка сверху"));
        self.preset_pick = "Вебка сверху".into();
        let pr = self.presets.get("Вебка сверху").cloned().unwrap();
        self.e.mode = "fill".into();
        self.apply_preset_now(&pr)
    }

    pub fn is_exporting(&self) -> bool {
        self.exporting
    }

    pub fn seek_test(&mut self, t: f64) {
        self.player.seek(t);
    }

    pub fn export_test(&mut self) {
        self.export();
    }

    pub fn add_banner_test(&mut self) -> Option<String> {
        self.refresh_assets();
        if self.banner_files.is_empty() {
            return Some("баннеров в папке нет".into());
        }
        self.banner_pick = 0;
        self.bn_next.t = 1.0;
        self.bn_next.d = 1.5;
        self.bn_next.pause = true;
        self.add_banner();
        Some(format!("баннеров: {}, остановки {:?}", self.e.banners.len(), self.e.pauses()))
    }

    pub fn sub_drag_test(&mut self) -> String {
        let before = format!("{:?}", self.e.subs.iter().map(|x| (x.t0, x.t1)).collect::<Vec<_>>());
        self.drag_sub(1, 0, 0.0, 2.6); // сдвиг второй фразы
        self.drag_sub(0, 2, 0.0, 3.5); // растяжка первой упирается во вторую
        self.drag_sub(1, 1, 0.0, 2.0); // начало второй не заходит на первую
        self.sub_sel = Some(1);
        format!("фразы до {before} после {:?}", self.e.subs.iter().map(|x| (x.t0, x.t1)).collect::<Vec<_>>())
    }

    /// Запускает просмотр с заданной громкостью (в проверке — 0, чтобы не шуметь).
    pub fn play_test(&mut self, volume: f32) {
        self.e.volume = volume;
        self.player.set_volume(volume);
        self.toggle_play();
    }

    pub fn clock_test(&self) -> String {
        format!("{} место {:.2} кадр {:.2} идёт {}", self.player.clock_name(), self.player.now_pos(), self.player.pos, self.player.playing)
    }

    pub fn stop_test(&mut self) {
        if self.player.playing {
            self.toggle_play();
        }
        self.e.volume = 1.0;
        self.player.set_volume(1.0);
    }

    /// Открывает инструмент, не прокручивая экран: видно верх редактора.
    pub fn tool_top_test(&mut self, tool: usize) {
        self.tool = tool;
        self.tool_t0 = -10.0;
        self.scale = 1.0;
        self.scroll_tools = false;
    }

    pub fn tool_test(&mut self, tool: usize, scale: f32) {
        self.tool = tool;
        self.tool_t0 = -10.0;
        self.scale = scale;
        self.scroll_tools = tool == 2;
    }
}

/// Кружок цвета: выбранный обведён кольцом.
fn swatch(ui: &mut Ui, p: &Pal, rgb: [u8; 3], on: bool, tip: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(30.0, 28.0), Sense::click());
    let k = ui.ctx().animate_bool(resp.id, on);
    let pnt = ui.painter();
    pnt.circle_filled(r.center(), 9.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
    pnt.circle_stroke(r.center(), 9.0, Stroke::new(1.0, p.muted.gamma_multiply(0.55)));
    if k > 0.01 {
        pnt.circle_stroke(r.center(), 12.5, Stroke::new(2.0, p.accent.gamma_multiply(k)));
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(tip)
}

/// Кнопка вида клипа: на всю ширину колонки, выбранная подсвечена, подсветка плавная.
fn mode_button(ui: &mut Ui, p: &Pal, text: &str, on: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
    let s = ui.ctx().animate_bool_with_time(resp.id.with("s"), on, 0.2);
    let base = w::lerp(p.soft, p.soft_hover, h);
    let fill = w::lerp(base, if p.dark { p.accent } else { p.sel }, s);
    ui.painter().rect_filled(r, CornerRadius::same(9), fill);
    let fg = if p.dark { w::lerp(p.text, p.on_accent, s) } else { p.text };
    ui.painter().text(r.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, text, w::fb(13.5), fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Текстура из кэша или новая. Отдельная функция, чтобы не занимать весь редактор на время рисования.
fn tex_in(ctx: &egui::Context, cache: &mut HashMap<String, (TextureHandle, [usize; 2])>, key: &str, make: impl FnOnce() -> Option<RgbaImage>) -> Option<(egui::TextureId, [usize; 2])> {
    if let Some((t, s)) = cache.get(key) {
        return Some((t.id(), *s));
    }
    let im = make()?;
    let size = [im.width() as usize, im.height() as usize];
    let t = ctx.load_texture(key, ColorImage::from_rgba_unmultiplied(size, im.as_raw()), TextureOptions::LINEAR);
    let id = t.id();
    if cache.len() > 400 {
        cache.clear();
    }
    cache.insert(key.into(), (t, size));
    Some((id, size))
}

/// Выбор шрифта с поиском: сначала основные, потом свои, потом все шрифты Windows. Возвращает true, если шрифт сменили.
fn font_picker(ui: &mut Ui, p: &Pal, id: &str, cur: &mut String, width: f32) -> bool {
    let mut changed = false;
    let fid = egui::Id::unique(("fontq", id));
    egui::ComboBox::from_id_salt(id).selected_text(cur.clone()).width(width).height(420.0).show_ui(ui, |ui| {
        let mut q: String = ui.data(|d| d.get_temp(fid)).unwrap_or_default();
        let r = ui.add(egui::TextEdit::singleline(&mut q).hint_text("поиск шрифта").desired_width(width.max(200.0)));
        if r.changed() {
            ui.data_mut(|d| d.insert_temp(fid, q.clone()));
        }
        r.request_focus();
        let ql = q.trim().to_lowercase();
        let list = paint::list();
        let mut group = 255u8;
        for e in list.iter().filter(|e| ql.is_empty() || e.name.to_lowercase().contains(&ql)) {
            if e.group != group {
                group = e.group;
                let head = match group {
                    0 => "Основные",
                    1 => "Свои шрифты",
                    _ => "Шрифты Windows",
                };
                ui.label(egui::RichText::new(head).font(w::fb(12.0)).color(p.muted));
            }
            let label = if e.cyr { e.name.clone() } else { format!("{} · без кириллицы", e.name) };
            if ui.selectable_label(*cur == e.name, label).clicked() && *cur != e.name {
                *cur = e.name.clone();
                changed = true;
                ui.close();
            }
        }
    });
    changed
}

/// Кнопки «Добавить шрифт» и «Папка шрифтов». Возвращает подсказку для строки состояния.
fn font_buttons(ui: &mut Ui, p: &Pal) -> Option<String> {
    let mut note = None;
    if w::button(ui, p, "Добавить шрифт…", Kind::Soft).on_hover_text("Файлы .ttf, .otf, .ttc копируются в папку «Шрифты» программы").clicked() {
        if let Some(files) = rfd::FileDialog::new().add_filter("Шрифты", &["ttf", "otf", "ttc"]).pick_files() {
            let n = paint::add_files(&files);
            note = Some(if n > 0 { format!("Добавлено шрифтов: {n}. Они в начале списка, в разделе «Свои шрифты».") } else { "Не получилось скопировать шрифт.".into() });
        }
    }
    if w::button(ui, p, "Папка шрифтов", Kind::Soft).on_hover_text("Положи туда свои шрифты и нажми «Обновить»").clicked() {
        crate::app::open_path(&paint::user_fonts_dir().to_string_lossy());
    }
    if w::button(ui, p, "Обновить", Kind::Soft).clicked() {
        let n = paint::rescan();
        note = Some(format!("Список шрифтов обновлён: {n}."));
    }
    note
}
