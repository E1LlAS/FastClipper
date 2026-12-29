//! Открытые медиа для редактора. Галерея не обращается к аккаунтам.
use crate::w::{self, Kind, Pal};
use egui::{vec2, ColorImage, RichText, TextureHandle, TextureOptions};
use image::{AnimationDecoder, ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::{BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{atomic::{AtomicBool, AtomicU64, Ordering}, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod catalog;
use catalog::{Entry, Page};
const TABS: &[&str] = &["GIF", "Эмодзи Twitch", "Telegram"];
const MAX_BYTES: u64 = 20 * 1024 * 1024;
const MAX_PIXELS: u32 = 2048;
const MAX_MS: u64 = 20_000;
const MAX_FRAMES: usize = 600;
const ANIMATION_SIDE: u32 = 512;
const TELEGRAM: &str = "https://raw.githubusercontent.com/TelegramMessenger/TelegramStickersImport/b8951c8a02b245142142d341644d0756cf16278c/Example/Source/";
const TELEGRAM_SOURCE: &str = "https://github.com/TelegramMessenger/TelegramStickersImport/blob/b8951c8a02b245142142d341644d0756cf16278c/LICENSE";
const TWITCH_SOURCE: &str = "https://help.twitch.tv/s/article/emotes";
const TWITCH_CDN: &str = "https://static-cdn.jtvnw.net/emoticons/v2/";

#[derive(Clone, Copy)]
struct Item {
    name: &'static str,
    file: &'static str,
    thumb: &'static str,
    source: &'static str,
}

const GIFS: &[Item] = &[
    Item { name: "Стрелка вниз", file: "f/fd/Arrows_down_animated.gif", thumb: "", source: "File:Arrows_down_animated.gif" },
    Item { name: "Фейерверк", file: "e/e1/Wikipedia20_animated_Fireworks_1MB.gif", thumb: "", source: "File:Wikipedia20_animated_Fireworks_1MB.gif" },
    Item { name: "Огонь", file: "b/b3/SimpleFire.gif", thumb: "", source: "File:SimpleFire.gif" },
    Item { name: "Любовь", file: "f/f3/Animation_love.gif", thumb: "", source: "File:Animation_love.gif" },
    Item { name: "Мяч", file: "a/a4/Animexample.gif", thumb: "", source: "File:Animexample.gif" },
    Item { name: "Загрузка", file: "a/a1/Animation_-_Loading.gif", thumb: "", source: "File:Animation_-_Loading.gif" },
    Item { name: "Вращение", file: "9/9a/Spin%401x-1.0s-200px-200px.gif", thumb: "", source: "File:Spin%401x-1.0s-200px-200px.gif" },
    Item { name: "Сердце", file: "e/e3/Animated_heart5.gif", thumb: "", source: "File:Animated_heart5.gif" },
];

const TWITCH: &[Item] = &[
    Item { name: "Kappa", file: "25", thumb: "", source: TWITCH_SOURCE },
    Item { name: "Keepo", file: "1902", thumb: "", source: TWITCH_SOURCE },
    Item { name: "Kreygasm", file: "41", thumb: "", source: TWITCH_SOURCE },
    Item { name: "FrankerZ", file: "65", thumb: "", source: TWITCH_SOURCE },
    Item { name: "KappaRoss", file: "70433", thumb: "", source: TWITCH_SOURCE },
    Item { name: "WutFace", file: "28087", thumb: "", source: TWITCH_SOURCE },
    Item { name: "LUL", file: "425618", thumb: "", source: TWITCH_SOURCE },
    Item { name: "ResidentSleeper", file: "245", thumb: "", source: TWITCH_SOURCE },
    Item { name: "HeyGuys", file: "30259", thumb: "", source: TWITCH_SOURCE },
    Item { name: "4Head", file: "354", thumb: "", source: TWITCH_SOURCE },
];

const STICKERS: &[Item] = &[
    Item { name: "Кот-пилот", file: "s-1.png", thumb: "", source: TELEGRAM_SOURCE },
    Item { name: "Самолёт", file: "s-2.png", thumb: "", source: TELEGRAM_SOURCE },
    Item { name: "Кот в очках", file: "s-3.png", thumb: "", source: TELEGRAM_SOURCE },
    Item { name: "Картошка", file: "v-1.webm", thumb: "v-1-thumb.png", source: TELEGRAM_SOURCE },
    Item { name: "Яблоко", file: "v-2.webm", thumb: "v-2-thumb.png", source: TELEGRAM_SOURCE },
    Item { name: "Груша", file: "v-3.webm", thumb: "v-3-thumb.png", source: TELEGRAM_SOURCE },
];

fn items(tab: usize) -> &'static [Item] {
    [GIFS, TWITCH, STICKERS][tab]
}

fn source_link(ui: &mut egui::Ui, label: &str, url: impl ToString) -> egui::Response {
    let font = w::f(w::T_HINT);
    // Keep the native link's name, text selection and wrap point. Only its
    // original arrow is transparent, leaving exactly its advance for the vector.
    let mut job = egui::text::LayoutJob::default();
    for run in [
        RichText::new(format!("{label} ")).font(font.clone()),
        RichText::new("\u{2197}").font(font.clone()).color(egui::Color32::TRANSPARENT),
    ] {
        run.append_to(&mut job, ui.style(), egui::FontSelection::Default, ui.text_valign());
    }
    let link = ui.hyperlink_to(job, url);
    // In horizontal_wrapped the cursor ends on the last line even if the
    // link's bounding rectangle spans more than one line.
    let row = ui.cursor();
    let right = row.left() - ui.spacing().item_spacing.x;
    let ink = ui.visuals().hyperlink_color;
    let line = ui.painter().layout_no_wrap("Нн".into(), font.clone(), ink);
    let y = row.center().y - line.size().y * 0.5 - w::label_top(ui.painter(), &line, 0.);
    let advance = ui.fonts_mut(|f| f.glyph_width(&font, '\u{2197}'));
    let size = (advance + 1.5).clamp(10., w::T_HINT);
    let center = egui::pos2(right - advance.max(size) * 0.5, y);
    w::icon_hover_for(ui, center, '\u{e5de}', size, ink, link.id, link.hovered() || link.has_focus());
    link
}

impl Item {
    fn url(self, tab: usize, thumb: bool) -> String {
        let file = if thumb && !self.thumb.is_empty() { self.thumb } else { self.file };
        match tab {
            0 => format!("https://upload.wikimedia.org/wikipedia/commons/{file}"),
            1 => twitch_url(file),
            _ => format!("{TELEGRAM}{file}"),
        }
    }

    fn source(self, tab: usize) -> String {
        if tab == 0 { format!("https://commons.wikimedia.org/wiki/{}", self.source) } else { self.source.into() }
    }
}

fn twitch_url(id: &str) -> String {
    format!("{TWITCH_CDN}{id}/default/dark/3.0")
}

fn twitch_id(input: &str) -> Option<&str> {
    let input = input.trim();
    let id = input.strip_prefix(TWITCH_CDN).map_or(input, |rest| {
        rest.split('/').next().unwrap_or_default()
    });
    let digits = !id.is_empty() && id.len() <= 24 && id.bytes().all(|b| b.is_ascii_digit());
    let modern = id.strip_prefix("emotesv2_").is_some_and(|tail| {
        tail.len() == 32 && tail.bytes().all(|b| b.is_ascii_hexdigit())
    });
    (digits || modern).then_some(id)
}

pub struct ReadyMedia {
    pub path: PathBuf,
    pub aspect: f64,
    pub duration: Option<f64>,
    pub name: String,
}

pub(crate) fn prepare_local(path:&Path)->Result<ReadyMedia,String>{
    let name=path.file_stem().unwrap_or_default().to_string_lossy();
    let bytes=read_bounded(BufReader::new(fs::File::open(path).map_err(|e|e.to_string())?))?;
    prepare(&cache(),&bytes,&name,None)
}

enum Thumbnail {
    Ready(TextureHandle),
    Gone,
    Failed,
}

type PreviewJob = mpsc::Receiver<Result<RgbaImage, String>>;
type SearchJob = mpsc::Receiver<Result<Page, String>>;

#[derive(Default)]
pub struct Library {
    pub open: bool,
    tab: usize,
    query: String,
    selected: Option<Entry>,
    thumbs: HashMap<String, Thumbnail>,
    preview_jobs: HashMap<String,PreviewJob>,
    search: Option<SearchJob>,
    results: Option<Page>,
    page: usize,
    submitted: String,
    recent: Vec<String>,
    import: Option<mpsc::Receiver<Result<ReadyMedia, String>>>,
    error: Option<String>,
}

impl Library {
    pub fn reset_clip(&mut self) {
        self.open = false;
        self.search = None;
        self.import = None;
        self.error = None;
    }

    pub fn busy(&self) -> bool {
        self.import.is_some()
    }

    pub fn test_search(&mut self,ctx:&egui::Context,tab:usize,query:&str) {
        self.clear_search();
        self.tab=tab;
        self.query=query.into();
        self.lookup(ctx,1);
    }

    pub fn pick_local(&mut self, ctx: &egui::Context) {
        let extensions = &["gif", "webp", "png", "apng", "jpg", "jpeg", "webm", "tgs"];
        if let Some(path) = rfd::FileDialog::new().add_filter(crate::t("GIF, изображения и стикеры"), extensions).pick_file() {
            self.import_file(ctx, path);
        }
    }

    pub fn import_file(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.start_import(ctx, move || prepare_local(&path));
    }

    fn add_online(&mut self, ctx: &egui::Context, item: Entry) {
        self.start_import(ctx, move || {
            import_entry(&cache(), &item)
        });
    }

    fn start_import(&mut self, ctx: &egui::Context, run: impl FnOnce() -> Result<ReadyMedia, String> + Send + 'static) {
        if self.busy() { return; }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.import = Some(rx);
        self.error = None;
        std::thread::spawn(move || {
            let _ = tx.send(run());
            ctx.request_repaint();
        });
    }

    pub fn poll(&mut self) -> Option<Result<ReadyMedia, String>> {
        match self.import.as_ref()?.try_recv() {
            Ok(result) => {
                self.import = None;
                if self.open {
                    if let Err(error) = &result {
                        self.error = Some(error.clone());
                    } else {
                        self.open = false;
                    }
                }
                Some(result)
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.import = None;
                self.error = Some(crate::t("Импорт прервался. Попробуй ещё раз.").into());
                Some(Err(self.error.clone().unwrap_or_default()))
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }

    fn clear_search(&mut self) {
        self.search=None;
        self.results=None;
        self.error=None;
        self.selected=None;
        self.submitted.clear();
        self.page=1;
    }

    fn lookup(&mut self,ctx:&egui::Context,page:usize) {
        if self.busy() {return;}
        let tab=self.tab;
        let query=self.query.trim().to_owned();
        if query.is_empty() || tab==1 { self.clear_search(); return; }
        if tab==2 && catalog::pack_name(&query).is_none() {
            self.error=Some(crate::t("Подойдёт ссылка t.me/addstickers/… или t.me/addemoji/…").into());
            return;
        }
        let (tx,rx)=mpsc::channel();
        self.search=Some(rx);
        self.results=None;
        self.selected=None;
        self.page=page;
        self.submitted=query.clone();
        self.error=None;
        let ctx=ctx.clone();
        std::thread::spawn(move || {
            let _=tx.send(catalog::lookup(tab,&query,page));
            ctx.request_repaint();
        });
    }

    fn poll_catalog(&mut self,ctx:&egui::Context) {
        if let Some(rx)=&self.search {
            let answer=match rx.try_recv(){
                Ok(v)=>Some(v),
                Err(mpsc::TryRecvError::Disconnected)=>Some(Err(crate::t("Запрос прерван. Повтори поиск.").to_owned())),
                Err(mpsc::TryRecvError::Empty)=>None
            };
            if let Some(answer)=answer {
                self.search=None;
                match answer {
                    Ok(page)=>{
                        if self.tab==2
                            && let Some(name)=catalog::pack_name(&self.submitted) {
                            self.recent.retain(|n|!n.eq_ignore_ascii_case(name));
                            self.recent.insert(0,name.to_owned());
                            self.recent.truncate(3);
                            }
                        self.results=Some(page);
                    }
                    Err(e)=>self.error=Some(e),
                }
            }
        }
        self.preview_jobs.retain(|id,job| match job.try_recv(){
            Ok(result)=>{
                let thumb=match result {
                    Ok(img)=>{
                        let size=[img.width() as usize,img.height() as usize];
                        let image=ColorImage::from_rgba_unmultiplied(size,img.as_raw());
                        Thumbnail::Ready(ctx.load_texture(id.clone(),image,TextureOptions::LINEAR))
                    }
                    Err(msg) if msg==REMOVED=>Thumbnail::Gone,
                    Err(_)=>Thumbnail::Failed,
                };
                self.thumbs.insert(id.clone(),thumb);
                false
            }
            Err(mpsc::TryRecvError::Disconnected)=>{self.thumbs.insert(id.clone(),Thumbnail::Failed);false}
            Err(mpsc::TryRecvError::Empty)=>true
        });
        // В Openverse встречаются устаревшие ссылки на удалённые GIF.
        // Убираем их только после отпускания мыши, чтобы соседняя карточка
        // не переместилась под курсор в середине щелчка.
        if self.tab==0 && !ctx.input(|i|i.pointer.any_down() || i.pointer.any_released())
            && let Some(page)=&mut self.results {
            let gone=|e:&Entry|matches!(self.thumbs.get(&e.id),Some(Thumbnail::Gone));
            page.entries.retain(|entry|!gone(entry));
            if self.selected.as_ref().is_some_and(gone) {self.selected=None;}
            }
        if self.thumbs.len()>128 {
            let results=self.results.as_ref();
            self.thumbs.retain(|key,_|results.is_some_and(|r|r.entries.iter().any(|e|&e.id==key)));
        }
    }

    fn load_thumbnail(&mut self,ctx:&egui::Context,item:Entry) {
        let (tx,rx)=mpsc::channel();
        self.preview_jobs.insert(item.id.clone(),rx);
        let ctx=ctx.clone();
        std::thread::spawn(move || {
            let _=tx.send(entry_thumb(&cache(),&item));
            ctx.request_repaint();
        });
    }

    pub fn show(&mut self, ctx: &egui::Context, p: &Pal) {
        if !self.open { return; }
        self.poll_catalog(ctx);
        let mut close=false;
        let mut pick_local=false;
        let mut add_online=false;
        let mut next_thumb=Vec::new();
        let mut custom_id=None;
        let modal=egui::Modal::new(egui::Id::unique("media_library"))
            .backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(20))
            .show(ctx,|ui|{
                let area=ctx.content_rect().size();
                ui.set_width((area.x-56.0).clamp(245.0,562.0));
                w::title(ui,p,crate::t("Библиотека медиа"),w::T_TITLE);
                ui.add_space(w::GAP_S);
                let tabs=if ui.available_width()<370.0 {&["GIF","Twitch","Telegram"][..]} else {TABS};
                if w::seg(ui,p,"media_library_tabs",tabs,&mut self.tab){
                    self.query.clear();
                    self.clear_search();
                }
                ui.add_space(w::GAP_S);
                let hint=match self.tab {
                    1=>crate::t("Название, ID или CDN-ссылка Twitch"),
                    2=>crate::t("Ссылка на набор стикеров или эмодзи"),
                    _=>crate::t("Найти GIF в интернете"),
                };
                let mut launch=None;
                let busy=self.busy();
                let mut reset=false;
                ui.horizontal(|ui|{
                    ui.spacing_mut().item_spacing.x=5.;
                    let button=if self.tab==2 {crate::t("Открыть")} else {crate::t("Найти")};
                    let space=if self.tab==1 {0.0} else {w::button_width(ui,button)+6.0};
                    let width=(ui.available_width()-space-39.).max(60.);
                    let search=w::input(ui,p,&mut self.query,hint,width);
                    if search.changed() {self.clear_search();}
                    let enter=search.lost_focus() && ui.input(|i|i.key_pressed(egui::Key::Enter));
                    if w::button_dim(ui,p,"×",Kind::Soft,!self.query.is_empty(),false).on_hover_text(crate::t("Очистить запрос")).clicked(){reset=true;}
                    if self.tab!=1 {
                        let ready=!busy && !self.query.trim().is_empty() && self.search.is_none();
                        if (w::button_dim(ui,p,button,Kind::Accent,ready,false).clicked() || enter) && ready {launch=Some(1);}
                    }
                });
                if reset {self.query.clear();self.clear_search();}
                if self.tab==2 {
                    ui.horizontal_wrapped(|ui|{
                        ui.spacing_mut().item_spacing.x=5.;
                        w::label(ui,p,crate::t("Примеры"),w::T_HINT,true);
                        for (name,tip) in [("HotCherry",crate::t("Набор стикеров")),("EmojiStatus",crate::t("Набор эмодзи"))] {
                            if w::button(ui,p,name,Kind::Soft).on_hover_text(tip).clicked() && !busy {
                                self.query=name.into();launch=Some(1);
                            }
                        }
                        let mut free=ui.available_width()-12.;
                        if self.recent.iter().any(|n|!matches!(n.as_str(),"HotCherry"|"EmojiStatus")) && free>137. {
                            w::label(ui,p,crate::t("Недавние"),w::T_HINT,true);
                            free=ui.available_width()-12.;
                        } else {free=0.;}
                        for name in self.recent.iter().filter(|n|!matches!(n.as_str(),"HotCherry"|"EmojiStatus")) {
                            let label=if name.len()<=16 {name.clone()} else {format!("{}…",&name[..15])};
                            free-=w::button_width(ui,&label)+5.;
                            if free<0. {break;}
                            if w::button(ui,p,&label,Kind::Soft).on_hover_text(name).clicked() {self.query=name.clone();launch=Some(1);}
                        }
                    });
                    w::wrap(ui,p,crate::t("Поиск по имени публичного набора через StickersAPI."),w::T_HINT,true);
                } else if self.tab==0 {
                    ui.horizontal_wrapped(|ui|{
                        if w::button(ui,p,"Анимированные стикеры",Kind::Soft).on_hover_text(crate::t("Открыть коллекцию Wikimedia в Openverse")).clicked() && !busy {
                            self.query="Giphy stickers".into(); launch=Some(1);
                        }
                        w::label(ui,p,crate::t("Поиск в Openverse"),w::T_HINT,true);
                        source_link(ui,crate::t("Искать на GIPHY"),catalog::giphy(&self.query))
                            .on_hover_text(crate::t("Открыть запрос в браузере. Для своего файла нажми «Импорт файла…»."));
                    });
                }
                if let Some(page)=launch {self.lookup(ctx,page);}
                custom_id=(self.tab==1).then(||twitch_id(&self.query).map(str::to_owned)).flatten();
                let query=self.query.trim().to_lowercase();
                let builtin:Vec<_>=if self.results.is_none() && self.search.is_none() {
                    items(self.tab).iter().copied().filter(|item|item.name.to_lowercase().contains(&query))
                        .map(|item|Entry::from_item(item,self.tab)).collect()
                }else{Vec::new()};
                let matches=self.results.as_ref().map_or(builtin.as_slice(),|p|p.entries.as_slice());
                let mut next_page=None;
                if let Some(page)=&self.results {
                    ui.horizontal(|ui|{
                        if self.tab==0 && (page.next || self.page>1) {
                            if w::button_dim(ui,p,"‹",Kind::Soft,self.page>1,false).on_hover_text(crate::t("Назад")).clicked() && self.page>1 {next_page=Some(self.page-1);}
                            if w::button_dim(ui,p,"›",Kind::Soft,page.next,false).on_hover_text(crate::t("Дальше")).clicked() && page.next {next_page=Some(self.page+1);}
                        }
                        ui.add(egui::Label::new(RichText::new(&page.title).font(w::fb(w::T_TEXT)).color(p.text)).truncate())
                            .on_hover_text(&page.title);
                    });
                }
                ui.add_space(w::GAP_S);
                // Запас под подсказку и повтор загрузки превью на небольших экранах.
                let grid_height=(area.y-390.).clamp(94.,302.);
                if matches.is_empty(){
                    ui.allocate_ui(vec2(ui.available_width(),grid_height.min(140.)),|ui|{
                        if self.search.is_some(){
                            ui.horizontal(|ui|{ui.spinner(); w::label(ui,p,crate::t("Загружаю…"),w::T_TEXT,true);});
                        } else if let Some(id)=&custom_id {w::label(ui,p,crate::tf!("Эмодзи Twitch · {id}"),w::T_TEXT,false);}
                        else if self.error.is_none() {
                            let message=if self.results.is_some() {crate::t("Ничего не найдено. Попробуй другое слово или запрос на английском.")}
                                else if self.tab==2 {crate::t("Нажми «Открыть», чтобы посмотреть набор.")}
                                else if self.tab==0 {crate::t("Нажми Enter или «Найти» для поиска GIF в интернете.")}
                                else {crate::t("Ничего не найдено.")};
                            w::wrap(ui,p,message,w::T_TEXT,true);
                        }
                    });
                } else {
                    let cols=if ui.available_width()<375.0 {2} else {4};
                    let width=(ui.available_width()-12.0-(cols-1) as f32*ui.spacing().item_spacing.x)/cols as f32;
                    let scroll=&mut ui.spacing_mut().scroll;
                    scroll.floating=false;
                    scroll.bar_width=7.;
                    scroll.dormant_handle_opacity=0.85;
                    egui::ScrollArea::vertical().id_salt(("media_library_items", self.tab, &query,self.page))
                        .min_scrolled_height(grid_height).max_height(grid_height)
                        .show_rows(ui,91.,matches.len().div_ceil(cols),|ui,rows|{
                            for row in rows {
                                let start=row*cols;
                                ui.horizontal(|ui|{
                                    for item in &matches[start..(start+cols).min(matches.len())] {
                                        let selected=self.selected.as_ref().is_some_and(|sel|sel.id==item.id);
                                        let (rect,hit)=ui.allocate_exact_size(vec2(width,91.),egui::Sense::click());
                                        if hit.clicked() || hit.double_clicked(){self.selected=Some(item.clone());self.error=None;}
                                        if hit.double_clicked(){add_online=true;}
                                        let fill=if selected || hit.hovered(){p.soft_hover}else{p.soft};
                                        let stroke=if selected{p.accent}else{fill};
                                        ui.painter().rect(rect,8.,fill,egui::Stroke::new(2.,stroke),egui::StrokeKind::Inside);
                                        let center=rect.center_top()+vec2(0.,33.);
                                        match self.thumbs.get(&item.id) {
                                            Some(Thumbnail::Ready(tex))=>{
                                                let size=tex.size_vec2();
                                                let scaled=size*(56.0/size.y).min((width-10.)/size.x);
                                                ui.painter().image(tex.id(),egui::Rect::from_center_size(center,scaled),
                                                    egui::Rect::from_min_max(egui::Pos2::ZERO,egui::pos2(1.,1.)),egui::Color32::WHITE);
                                            }
                                            Some(Thumbnail::Failed|Thumbnail::Gone)=>{ui.painter().text(center,egui::Align2::CENTER_CENTER,crate::t("Нет превью"),w::f(w::T_HINT),p.muted);}
                                            None=>{
                                                ui.painter().text(center,egui::Align2::CENTER_CENTER,crate::t("Загружаю…"),w::f(w::T_HINT),p.muted);
                                                if !self.preview_jobs.contains_key(&item.id) && self.preview_jobs.len()+next_thumb.len()<4 {next_thumb.push(item.clone());}
                                            }
                                        }
                                        let label=egui::Rect::from_min_max(rect.left_bottom()+vec2(5.,-23.),rect.right_bottom()-vec2(5.,2.));
                                        ui.place(label,egui::Label::new(RichText::new(&item.title).font(w::f(w::T_HINT)).color(p.text)).truncate().selectable(false));
                                        hit.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&item.info);
                                    }
                                });
                            }
                        });
                }
                ui.add_space(w::GAP_S);
                ui.horizontal_wrapped(|ui|{
                    let source=if self.results.is_some() {if self.tab==2 {crate::t("Открыть набор")} else {crate::t("Оригинал")}}
                        else {["Wikimedia Commons","Twitch",crate::t("Примеры Telegram · MIT")][self.tab]};
                    if let Some(item)=&self.selected {
                        if self.results.is_some() {
                            source_link(ui,source,&item.source);
                        } else {
                            ui.hyperlink_to(RichText::new(source).font(w::f(w::T_HINT)),&item.source);
                        }
                        if !item.credit.is_empty(){
                            ui.add(egui::Label::new(RichText::new(&item.info).font(w::f(w::T_HINT)).color(p.muted)).truncate()).on_hover_text(&item.credit);
                        }
                    } else if let Some(page)=&self.results {
                        source_link(ui,if self.tab==0 {"Openverse"} else {source},&page.source);
                    } else {w::label(ui,p,source,w::T_HINT,true);}
                    if matches.iter().any(|item|matches!(self.thumbs.get(&item.id),Some(Thumbnail::Failed|Thumbnail::Gone)))
                        && w::button(ui,p,"Обновить превью",Kind::Ghost).clicked() {
                        self.thumbs.retain(|_,thumb|matches!(thumb,Thumbnail::Ready(_)));
                    }
                });
                if let Some(error)=&self.error {w::wrap(ui,p,error,w::T_HINT,false);}
                ui.add_space(w::GAP_S);
                ui.horizontal_wrapped(|ui|{
                    let ready=!busy && (self.selected.is_some() || custom_id.is_some());
                    add_online|=w::button_dim(ui,p,if busy{"Добавляю…"}else{"Добавить в клип"},Kind::Accent,ready,false).clicked()&&ready;
                    pick_local=w::button_dim(ui,p,"Импорт файла…",Kind::Soft,!busy,false)
                        .on_hover_text(crate::t("GIF, PNG, APNG, JPEG, WebP, TGS и стикеры WebM")).clicked()&&!busy;
                    close=w::button(ui,p,"Закрыть",Kind::Ghost).clicked();
                });
                if let Some(page)=next_page{self.lookup(ctx,page);}
            });
        if add_online {
            if let Some(id)=custom_id {
                let name=TWITCH.iter().find(|item|item.file==id).map_or_else(||format!("Twitch {id}"),|item|item.name.into());
                self.start_import(ctx,move||{
                    let url=twitch_url(&id);
                    let key=digest(url.as_bytes());
                    let root=cache();
                    if let Some(ready)=cached(&root,&key,&name){return Ok(ready);}
                    prepare(&root,&download(&url)?,&name,Some(&key))
                });
            } else if let Some(item)=self.selected.clone() { self.add_online(ctx,item); }
        }
        for item in next_thumb { self.load_thumbnail(ctx,item); }
        if pick_local {self.pick_local(ctx);}
        if close || modal.should_close() {self.open=false;self.search=None;}
    }
}

fn entry_thumb(root:&Path,item:&Entry)->Result<RgbaImage,String>{
    let img=thumbnail(root,&item.preview).or_else(|e|{
        if item.preview!=item.url && !item.credit.is_empty() {thumbnail(root,&item.url)}
        else {Err(e)}
    })?;
    Ok(fit_thumbnail(img))
}

fn import_entry(root:&Path,item:&Entry)->Result<ReadyMedia,String>{
    let asset=if let Some(ready)=cached(root,&item.id,&item.title){ready}
        else {prepare(root,&download(&item.url)?,&item.title,Some(&item.id))?};
    if !item.credit.is_empty() {
        fs::write(asset.path.with_extension("credits.txt"),&item.credit)
            .map_err(|_|crate::t("Не удалось сохранить автора и ссылку на GIF."))?;
    }
    Ok(asset)
}

pub fn credit_for(path:&str) -> Option<String> {
    let file=Path::new(path);
    let parent=file.parent()?;
    if parent.parent()!=Some(cache().as_path()) {return None;}
    let mut credit=String::new();
    fs::File::open(file.with_extension("credits.txt")).ok()?.take(2048).read_to_string(&mut credit).ok()?;
    (!credit.trim().is_empty()).then_some(credit)
}

fn cache() -> PathBuf {
    crate::store::app_dir().join("media-library-v1")
}

fn read_bounded(input: impl Read) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    input.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(crate::t("Размер файла превышает 20 МБ.").into());
    }
    Ok(bytes)
}

const REMOVED: &str="Файл удалён из каталога.";

fn download(url: &str) -> Result<Vec<u8>, String> {
    static NET: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    let net = NET.get_or_init(|| ureq::Agent::config_builder()
        .https_only(true).max_redirects(0)
        .timeout_global(Some(Duration::from_secs(12)))
        .user_agent("FastClipper/0.7 (https://github.com/E1LlAS/FastClipper)")
        .build().into());
    let mut response = net.get(url).call().map_err(|error| match error {
        ureq::Error::StatusCode(404|410) if url.starts_with("https://upload.wikimedia.org/") => REMOVED.to_owned(),
        ureq::Error::StatusCode(code) => crate::tf!("Сайт вернул HTTP {code}."),
        ureq::Error::Timeout(_) => crate::t("Сайт не ответил вовремя. Попробуй ещё раз.").into(),
        _ => crate::t("Не удалось связаться с сайтом. Проверь подключение.").into(),
    })?;
    if response.status() != 200 {
        return Err(crate::t("Источник вернул ошибку.").into());
    }
    read_bounded(response.body_mut().as_reader())
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn image_format(bytes: &[u8]) -> Result<ImageFormat, String> {
    match image::guess_format(bytes) {
        Ok(format @ (ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP)) => Ok(format),
        _ => Err(crate::t("Поддерживаются GIF, PNG, APNG, JPEG, WebP, TGS и WebM.").into()),
    }
}

fn limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_PIXELS);
    limits.max_image_height = Some(MAX_PIXELS);
    limits.max_alloc = Some(64 * 1024 * 1024);
    limits
}

fn read_image(bytes: &[u8], format: ImageFormat) -> Result<RgbaImage, String> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits());
    reader.decode().map(|img| img.into_rgba8()).map_err(|e| e.to_string())
}

fn thumbnail(root: &Path, url: &str) -> Result<RgbaImage, String> {
    let id = digest(url.as_bytes());
    let target = root.join(format!("thumb-v2-{id}.png"));
    if let Ok(img) = read_thumbnail(&target) {
        return Ok(img);
    }
    let data = download(url)?;
    let fmt=image_format(&data)?;
    let img = if fmt==ImageFormat::Gif {
        let mut decoder=image::codecs::gif::GifDecoder::new(Cursor::new(&data)).map_err(|e|e.to_string())?;
        decoder.set_limits(limits()).map_err(|e|e.to_string())?;
        let (w,h)=decoder.dimensions();
        let n=(3_000_000/w.max(1).saturating_mul(h.max(1))).clamp(2,16);
        decoder.into_frames().take(n as usize).filter_map(Result::ok).map(|f| f.into_buffer()).max_by_key(|frame| {
            let mut buckets=[0u32;32];
            let mut opaque=0;
            for pix in frame.pixels().step_by(5) {
                if pix[3]<32 {continue;}
                opaque+=1;
                let bucket=(pix[0] as usize + pix[1] as usize + pix[2] as usize)/24;
                buckets[bucket]+=1;
            }
            opaque*2-buckets.into_iter().max().unwrap_or(0)*2+opaque/10
        }).ok_or(crate::t("В GIF не найдено кадров."))?
    } else { read_image(&data,fmt)? };
    let img = image::DynamicImage::ImageRgba8(img).thumbnail(112, 112).into_rgba8();
    if let Ok(work) = TempFolder::new(root) {
        let temp = work.0.join("thumb.png");
        if img.save(&temp).is_ok() {
            let _ = publish(&temp, &target);
        }
    }
    Ok(img)
}

// В карточке 56×56 крупные прозрачные поля могут превратить анимацию в точку.
// Меняем только картинку для экрана, исходник и пропорции при вставке остаются прежними.
fn fit_thumbnail(img: RgbaImage) -> RgbaImage {
    let (w, h) = img.dimensions();
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    for (x, y, px) in img.enumerate_pixels() {
        if px[3] < 16 { continue; }
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + 1);
        bottom = bottom.max(y + 1);
    }
    if right <= left || bottom <= top { return img; }
    let side = (right - left).max(bottom - top);
    if side * 2 >= w.max(h) { return img; }
    let pad = (side / 10).max(1);
    let x = left.saturating_sub(pad);
    let y = top.saturating_sub(pad);
    image::imageops::crop_imm(&img, x, y, (right + pad).min(w) - x, (bottom + pad).min(h) - y).to_image()
}

fn read_thumbnail(path: &Path) -> Result<RgbaImage, String> {
    let bytes = read_bounded(fs::File::open(path).map_err(|e| e.to_string())?)?;
    read_image(&bytes, ImageFormat::Png)
}

struct TempFolder(PathBuf);

impl TempFolder {
    fn new(root: &Path) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(root).map_err(|e| e.to_string())?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let name = format!("tmp-{}-{now}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let dir = root.join(name);
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        Ok(Self(dir))
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

fn publish(src: &Path, dst: &Path) -> Result<(), String> {
    // Назначение появляется только после полной записи и проверки. Другой экземпляр
    // программы мог закончить импорт того же файла чуть раньше.
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) if dst.is_file() => Ok(()),
        Err(error) => Err(crate::tf!("Не удалось сохранить медиа. {error}")),
    }
}

fn asset_path(root: &Path, id: &str, name: &str, ext: &str) -> PathBuf {
    let label: String = name.chars().take(65).map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') { c } else { '_' }).collect();
    root.join(id).join(format!("{}.{ext}", label.trim()))
}

fn cached(root: &Path, id: &str, name: &str) -> Option<ReadyMedia> {
    ["png", "mov"].into_iter().map(|ext| asset_path(root, id, name, ext))
        .filter(|path| path.is_file()).find_map(|path| describe(path, name).ok())
}

fn describe(path: PathBuf, name: &str) -> Result<ReadyMedia, String> {
    let (size, duration) = if path.extension().is_some_and(|ext| ext == "mov") {
        let (duration, size, _) = crate::ff::probe(&path.to_string_lossy());
        if !(0.0..=MAX_MS as f64 / 1000.0 + 0.1).contains(&duration) || duration == 0.0 {
            return Err(crate::t("Не удалось прочитать длительность анимации.").into());
        }
        (size, Some(duration))
    } else {
        (image::image_dimensions(&path).map_err(|e| e.to_string())?, None)
    };
    Ok(ReadyMedia {
        path, aspect: f64::from(size.0) / f64::from(size.1.max(1)), duration, name: name.into(),
    })
}

fn prepare(root: &Path, data: &[u8], name: &str, remote_id: Option<&str>) -> Result<ReadyMedia, String> {
    let id = remote_id.map(str::to_owned).unwrap_or_else(|| digest(data));
    if let Some(ready) = cached(root, &id, name) {
        return Ok(ready);
    }
    let work = TempFolder::new(root)?;
    let file = if data.starts_with(&[0x1f, 0x8b]) {
        let raw = work.0.join("sticker.rgba");
        crate::tgs::render(data, &raw)?;
        // Однокадровые эмодзи должны растягиваться на любую длительность на шкале.
        if fs::metadata(&raw).map_err(|e|e.to_string())?.len() == 512*512*4 {
            let pixels = fs::read(&raw).map_err(|e|e.to_string())?;
            save_png(&work.0,RgbaImage::from_raw(512,512,pixels).ok_or(crate::t("Нет кадра в TGS."))?)?
        } else {
            let mut args = ["-f","rawvideo","-pix_fmt","rgba","-video_size","512x512","-framerate","30","-i"]
                .into_iter().map(OsString::from).collect::<Vec<_>>();
            args.push(raw.into_os_string());
            encode_mov(&work.0,args,false)?
        }
    } else if data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        convert_webm(&work.0, data)?
    } else {
        let format = image_format(data)?;
        let input = Cursor::new(data);
        match format {
            ImageFormat::Gif => {
                let mut decoder = image::codecs::gif::GifDecoder::new(input).map_err(|e| e.to_string())?;
                decoder.set_limits(limits()).map_err(|e| e.to_string())?;
                encode_frames(&work.0, decoder.into_frames())?
            }
            ImageFormat::WebP => {
                let mut decoder = image::codecs::webp::WebPDecoder::new(input).map_err(|e| e.to_string())?;
                decoder.set_limits(limits()).map_err(|e| e.to_string())?;
                if decoder.has_animation() {
                    encode_frames(&work.0, decoder.into_frames())?
                } else {
                    save_png(&work.0, read_image(data, format)?)?
                }
            }
            ImageFormat::Png => {
                let decoder = image::codecs::png::PngDecoder::with_limits(input, limits()).map_err(|e| e.to_string())?;
                if decoder.is_apng().map_err(|e| e.to_string())? {
                    let apng = decoder.apng().map_err(|e| e.to_string())?;
                    encode_frames(&work.0, apng.into_frames())?
                } else {
                    save_png(&work.0, read_image(data, format)?)?
                }
            }
            _ => save_png(&work.0, read_image(data, format)?)?,
        }
    };
    let mut ready = describe(file.clone(), name)?;
    let ext = file.extension().and_then(|ext| ext.to_str()).unwrap_or("png");
    let target = asset_path(root, &id, name, ext);
    fs::create_dir_all(root.join(&id)).map_err(|e| e.to_string())?;
    publish(&file, &target)?;
    ready.path = target;
    Ok(ready)
}

fn save_png(dir: &Path, img: RgbaImage) -> Result<PathBuf, String> {
    let file = dir.join("asset.png");
    img.save(&file).map_err(|e| e.to_string())?;
    Ok(file)
}

fn encode_frames(dir: &Path, mut frames: image::Frames<'_>) -> Result<PathBuf, String> {
    let first = frames.next().ok_or(crate::t("В файле нет кадров."))?.map_err(|e| e.to_string())?;
    let second = frames.next();
    if second.is_none() {
        return save_png(dir, first.into_buffer());
    }
    let mut concat = String::from("ffconcat version 1.0\n");
    let mut total = 0u64;
    let mut last_name = String::new();
    for (index, frame) in std::iter::once(Ok(first)).chain(second).chain(frames).enumerate() {
        let frame = frame.map_err(|e| e.to_string())?;
        let (num, den) = frame.delay().numer_denom_ms();
        let delay = ((f64::from(num) / f64::from(den)).round() as u64).max(10);
        total += delay;
        if index >= MAX_FRAMES || total > MAX_MS {
            return Err(crate::t("Анимация должна быть до 20 секунд и 600 кадров.").into());
        }
        let img = image::DynamicImage::ImageRgba8(frame.into_buffer());
        let img = if img.width().max(img.height()) > ANIMATION_SIDE {
            img.thumbnail(ANIMATION_SIDE, ANIMATION_SIDE)
        } else { img };
        last_name = format!("frame-{index:04}.png");
        img.save(dir.join(&last_name)).map_err(|e| e.to_string())?;
        concat.push_str(&format!("file '{last_name}'\noption framerate 1000\nduration {:.3}\n", delay as f64 / 1000.0));
    }
    concat.push_str(&format!("file '{last_name}'\noption framerate 1000\n"));
    let list = dir.join("frames.ffconcat");
    fs::write(&list, concat).map_err(|e| e.to_string())?;
    encode_mov(dir, vec!["-f".into(), "concat".into(), "-safe".into(), "0".into(),
        "-i".into(), list.into_os_string(), "-t".into(), format!("{:.3}", total as f64 / 1000.0).into()], true)
}

fn convert_webm(dir: &Path, data: &[u8]) -> Result<PathBuf, String> {
    let source = dir.join("input.webm");
    fs::write(&source, data).map_err(|e| e.to_string())?;
    let path = source.to_string_lossy();
    let (duration, (width, height), _) = crate::ff::probe(&path);
    if duration <= 0.0 || duration > MAX_MS as f64 / 1000.0 {
        return Err(crate::t("Видео стикера должно быть до 20 секунд.").into());
    }
    if width > MAX_PIXELS || height > MAX_PIXELS {
        return Err(crate::t("Стороны видео стикера должны быть до 2048 пикселей.").into());
    }
    let mut args = vec!["-f".into(), "matroska".into()];
    if let Some(decoder) = crate::ff::webm_decoder(&path) {
        args.extend(["-c:v".into(), decoder.into()]);
    }
    args.extend(["-i".into(), source.into_os_string(), "-t".into(), format!("{duration:.3}").into()]);
    encode_mov(dir, args, false)
}

fn encode_mov(dir: &Path, input: Vec<OsString>, image_frames: bool) -> Result<PathBuf, String> {
    let target = dir.join("asset.mov");
    let mut args: Vec<OsString> = ["-protocol_whitelist", "file,pipe", "-threads", "2", "-filter_threads", "1"]
        .into_iter().map(Into::into).collect();
    args.extend(input);
    args.extend(["-map", "0:v:0", "-an", "-sn", "-dn", "-vf"].map(OsString::from));
    // У GIF задержка принадлежит кадру. Дублируем его до конца задержки,
    // чтобы перемотка попадала внутрь задержки, а конец не обрезался.
    let fps = if image_frames { "fps=60," } else { "" };
    args.push(format!("{fps}scale=w='min(iw,512)':h='min(ih,512)':force_original_aspect_ratio=decrease,format=argb").into());
    args.extend(["-fps_mode", "vfr", "-c:v", "qtrle", "-pix_fmt", "argb", "-threads", "1"].map(OsString::from));
    args.push(target.clone().into_os_string());
    let result = crate::ff::run_stoppable(&args, &AtomicBool::new(false), Duration::from_secs(35));
    if result.status.success() && target.is_file() {
        Ok(target)
    } else {
        Err(crate::tf!("Не получилось подготовить анимацию. {}", crate::ff::err_text(&result)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_links_keep_native_rect_focus_and_enter() {
        // A bare egui context collects the platform command without dispatching it.
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let url = "https://example.invalid/source?item=17&lang=ru";
        for scale in [1., 1.25, 1.5] {
            for width in [245., 562.] {
                for label in ["Искать на GIPHY", "Открыть набор", "Оригинал", "Openverse"] {
                    let frame = |vector: bool, enter: Option<bool>| {
                        let mut raw = egui::RawInput::default();
                        raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
                        if let Some(pressed) = enter {
                            raw.events.push(egui::Event::Key {
                                key: egui::Key::Enter, physical_key: None, pressed,
                                repeat: false, modifiers: egui::Modifiers::NONE,
                            });
                        }
                        let mut response = None;
                        let mut out = ctx.run_ui(raw, |ui| {
                            ui.set_width(width);
                            ui.horizontal_wrapped(|ui| {
                                ui.add_space(180.);
                                let link = if vector {
                                    source_link(ui, label, url)
                                } else {
                                    ui.hyperlink_to(RichText::new(format!("{label} \u{2197}")).font(w::f(w::T_HINT)), url)
                                };
                                if vector && enter.is_none() { link.request_focus(); }
                                response = Some(link);
                            });
                        });
                        out.textures_delta.clear();
                        let urls: Vec<_> = out.platform_output.commands.into_iter().filter_map(|command| {
                            if let egui::OutputCommand::OpenUrl(open) = command {
                                Some((open.url, open.new_tab))
                            } else { None }
                        }).collect();
                        if enter == Some(true) {
                            assert_eq!(urls, [(url.to_string(), false)]);
                        } else {
                            assert!(urls.is_empty());
                        }
                        response.unwrap()
                    };
                    let old = frame(false, None);
                    for enter in [None, Some(true), Some(false)] {
                        let link = frame(true, enter);
                        assert_eq!(old.id, link.id);
                        assert_eq!(old.rect, link.rect, "{label}, {width}, {scale}");
                        assert_eq!(old.interact_rect, link.interact_rect);
                        assert_eq!(old.sense, link.sense);
                        assert!(link.has_focus());
                    }
                }
            }
        }
    }

    #[test]
    #[ignore="Публичные каталоги Telegram и Openverse, локальные FFmpeg и FFprobe"]
    fn public_catalog_media_import() {
        let run=TempFolder::new(&std::env::temp_dir()).unwrap();
        for (tab,q) in [(2,"https://t.me/addstickers/HotCherry"),(2,"t.me/addemoji/EmojiStatus"),(2,"Animals"),(0,"кот")] {
            let found=catalog::lookup(tab,q,1).unwrap();
            let item=found.entries.first().expect("ожидался непустой набор");
            let thumb=entry_thumb(&run.0,item).unwrap();
            assert!(thumb.width()>1 && thumb.height()>1);
            let asset=import_entry(&run.0,item).unwrap();
            assert_eq!(asset.path,import_entry(&run.0,item).unwrap().path);
            println!("{q} {} шт., превью {:?}, длительность {:?}",found.entries.len(),thumb.dimensions(),asset.duration);
            if tab==2 && q!="Animals" {
                let rgba=crate::ff::run(&["-i",&asset.path.to_string_lossy(),"-frames:v","5","-pix_fmt","rgba","-f","rawvideo","-"]);
                let frames:Vec<_>=rgba.stdout.chunks_exact(512*512*4).collect();
                if q.contains("EmojiStatus") {
                    assert_eq!(frames.len(),1);
                    assert!(asset.duration.is_none());
                } else {
                    assert_eq!(frames.len(),5);
                    assert!(asset.duration.unwrap()>1.0);
                    assert!(frames[0]!=frames[frames.len()-1]);
                }
                assert!(frames.iter().flat_map(|frame|frame.chunks_exact(4)).any(|p|p[3]==0));
                assert!(frames.iter().flat_map(|frame|frame.chunks_exact(4)).any(|p|p[3]>128));
            }
            if tab==0 {
                assert!(asset.path.with_extension("credits.txt").is_file());
                assert!(asset.duration.is_some());
            }
        }
    }

    #[test]
    fn invalid_content_cannot_be_imported() {
        assert!(image_format(b"<html>not an image</html>").is_err());
        assert!(read_bounded(std::io::repeat(0).take(MAX_BYTES + 1)).is_err());
        for (tab, collection) in [GIFS, TWITCH, STICKERS].into_iter().enumerate() {
            assert!(collection.iter().all(|item| item.url(tab, false).starts_with("https://")));
        }
    }

    #[test]
    fn twitch_id_always_uses_the_twitch_cdn() {
        assert_eq!(twitch_id("25"), Some("25"));
        let modern = "emotesv2_7e727b4e56dc4e5e9d8a63391d2e97fc";
        assert_eq!(twitch_id(&twitch_url(modern)), Some(modern));
        assert!(twitch_id("https://example.com/emoticons/v2/25/default/dark/3.0").is_none());
        assert!(twitch_id(&format!("{TWITCH_CDN}../25")).is_none());
    }

    #[test]
    fn small_preview_uses_the_visible_area_only() {
        let mut img = RgbaImage::new(112, 56);
        assert_eq!(fit_thumbnail(img.clone()).dimensions(), (112, 56));
        for x in 46..66 {
            img.put_pixel(x, 27, image::Rgba([255, 0, 0, 255]));
        }
        let thumb = fit_thumbnail(img.clone());
        assert_eq!(thumb.dimensions(), (24, 5));
        assert_eq!(thumb.pixels().filter(|p| p[3] > 0).count(), 20);
        img.put_pixel(0, 0, image::Rgba([0, 0, 0, 255]));
        assert_eq!(fit_thumbnail(img).dimensions(), (112, 56));
    }

    #[test]
    fn transparent_png_reuses_cache() {
        let root = TempFolder::new(&std::env::temp_dir()).unwrap();
        let mut png = Cursor::new(Vec::new());
        let img = RgbaImage::from_pixel(8, 4, image::Rgba([25, 100, 200, 87]));
        img.write_to(&mut png, ImageFormat::Png).unwrap();
        let ready = prepare(&root.0, png.get_ref(), "a/../♥", None).unwrap();
        assert_eq!(ready.aspect, 2.0);
        assert_eq!(ready.duration, None);
        assert!(ready.path.starts_with(&root.0));
        assert_eq!(prepare(&root.0, png.get_ref(), "a/../♥", None).unwrap().path, ready.path);
        assert_eq!(image::open(ready.path).unwrap().to_rgba8().get_pixel(0, 0).0, [25, 100, 200, 87]);
    }

    #[test]
    #[ignore = "Требуется локальный FFmpeg"]
    fn gif_preview_and_export_keep_animation_and_alpha() {
        use crate::{edit::{Banner, Edit}, ff, player::MediaPlayback};
        let folder = TempFolder::new(&std::env::temp_dir()).unwrap();
        let mut gif = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif);
            for (x0, delay, color) in [(0, 400, [255, 0, 0, 255]), (32, 600, [0, 255, 0, 255])] {
                let mut pixels = RgbaImage::new(64, 64);
                for y in 8..56 {
                    for x in x0 + 4..x0 + 28 {
                        pixels.put_pixel(x, y, image::Rgba(color));
                    }
                }
                encoder.encode_frame(image::Frame::from_parts(pixels, 0, 0, image::Delay::from_numer_denom_ms(delay, 1))).unwrap();
            }
        }
        let media = prepare(&folder.0, &gif, "Synthetic GIF", None).unwrap();
        let duration = media.duration.unwrap();
        assert!((duration - 1.0).abs() < 0.035);
        let path = media.path.to_string_lossy().into_owned();
        let mut preview = MediaPlayback::default();
        for (at, channel, opaque_x, clear_x) in [(0.15, 0, 120, 360), (0.65, 1, 360, 120)] {
            let deadline = std::time::Instant::now() + Duration::from_secs(8);
            let frame = loop {
                if let Some(frame) = preview.update(&path, media.aspect, at, false, 1.0).1 {
                    break frame;
                }
                assert!(std::time::Instant::now() < deadline, "Не отрисовался кадр на {at}");
                std::thread::sleep(Duration::from_millis(20));
            };
            let offset = |x| (frame.size[0] * (frame.size[1] / 2) + x) * 4;
            assert!(frame.rgba[offset(opaque_x) + channel] > 230);
            assert_eq!(frame.rgba[offset(opaque_x) + 3], 255);
            assert_eq!(frame.rgba[offset(clear_x) + 3], 0);
        }
        drop(preview);

        let base = folder.0.join("base.mp4");
        let output = ff::run(&["-f", "lavfi", "-i", "color=blue:s=180x320:r=30:d=1.5",
            "-c:v", "libx264", "-pix_fmt", "yuv420p", &base.to_string_lossy()]);
        assert!(ff::ok(&output), "{}", ff::err_text(&output));
        let mut edit = Edit::open(&base.to_string_lossy());
        edit.mode = "frame".into();
        edit.banners.push(Banner {
            path, x: 0.5, y: 0.5, w: 0.8, t: 0.0, d: duration, max: duration, video: true,
            pause: false, aspect: media.aspect, anim: "Без анимации".into(), out: "Без анимации".into(),
            vol: 1.0, sound: false, blur: false, chroma: None,
        });
        let export = folder.0.join("export.mp4");
        edit.export(&export).unwrap();
        for (at, channel, opaque_x, clear_x) in [("0.15", 0, 54, 126), ("0.65", 1, 126, 54)] {
            let png = folder.0.join("export-frame.png");
            let result = ff::run(&["-ss", at, "-i", &export.to_string_lossy(), "-frames:v", "1", "-threads", "1", &png.to_string_lossy()]);
            assert!(ff::ok(&result), "{}", ff::err_text(&result));
            let img = image::open(png).unwrap().to_rgb8();
            assert!(img.get_pixel(opaque_x, 160).0[channel] > 185);
            assert!(img.get_pixel(clear_x, 160).0[2] > 185);
        }
        // The red frame stays visible, green is keyed out, and transparent GIF pixels stay clear.
        edit.banners[0].chroma = Some(Default::default());
        let keyed = folder.0.join("keyed.mp4");
        edit.export(&keyed).unwrap();
        for (at, left) in [("0.15", 0), ("0.65", 2)] {
            let png = folder.0.join(format!("keyed-{at}.png"));
            let result = ff::run(&["-ss", at, "-i", &keyed.to_string_lossy(), "-frames:v", "1", "-threads", "1", &png.to_string_lossy()]);
            assert!(ff::ok(&result), "{}", ff::err_text(&result));
            let img = image::open(png).unwrap().to_rgb8();
            assert!(img.get_pixel(54, 160).0[left] > 185);
            assert!(img.get_pixel(126, 160).0[2] > 185);
        }
    }
}
