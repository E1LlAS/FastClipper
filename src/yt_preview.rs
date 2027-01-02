//! Карточки YouTube. Каждый запрос получает свой канал, старый ответ не заменит новый.
use crate::app::{fit_text, fmt_len, human, task::Job};
use crate::extra::{self, YtVideo};
use crate::store::{Clip, Shared};
use crate::w::{self, Pal};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Rect, Sense, Ui};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

fn valid_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub fn video_id(input: &str) -> Option<&str> {
    let s = input.trim();
    let s = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).unwrap_or(s);
    let (host, rest) = s.split_once('/')?;
    let rest = rest.split('#').next()?;
    let path = rest.split('?').next()?.trim_end_matches('/');
    let id = match host.to_ascii_lowercase().as_str() {
        "youtu.be" | "www.youtu.be" => path,
        "www.youtube.com" | "youtube.com" | "m.youtube.com" | "music.youtube.com" | "www.youtube-nocookie.com" => {
            if path == "watch" {
                rest.split_once('?')?.1.split('&').find_map(|q| q.strip_prefix("v="))?
            } else {
                let (kind, id) = path.split_once('/')?;
                if !matches!(kind, "live" | "shorts" | "embed" | "v") { return None; }
                id
            }
        }
        _ => return None,
    };
    valid_id(id).then_some(id)
}

fn cover(id: &str) -> Option<egui::ColorImage> {
    if !valid_id(id) { return None; }
    let mut response = crate::twitch::agent().get(format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg")).call().ok()?;
    if !response.status().is_success() { return None; }
    let bytes = response.body_mut().with_config().limit(2 * 1024 * 1024).read_to_vec().ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgb8();
    Some(egui::ColorImage::from_rgb([img.width() as usize, img.height() as usize], img.as_raw()))
}

enum Message {
    Videos(Result<Vec<YtVideo>, String>),
    Cover(String, egui::ColorImage),
}

#[derive(Default)]
pub struct Preview {
    rows: Vec<YtVideo>,
    search: Option<String>,
    selected: Option<String>,
    covers: HashMap<String, egui::TextureHandle>,
    rx: Option<crossbeam_channel::Receiver<Message>>,
    chat_frame: Option<Job<egui::ColorImage>>,
    stop: Arc<AtomicBool>,
    generation: u64,
    pub loading: bool,
    pub error: Option<String>,
    pub direct: bool,
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Preview {
    pub fn clear(&mut self) {
        let next = self.generation.wrapping_add(1);
        *self = Self::default();
        self.generation = next;
    }

    pub(crate) fn can_resume_search(&self, query: &str, visible: bool) -> bool {
        !visible && !self.direct && self.error.is_none() && (self.loading || !self.rows.is_empty())
            && self.search.as_deref() == Some(query.trim())
    }

    pub fn lookup(&mut self, input: &str, ctx: &egui::Context) {
        self.clear();
        if cfg!(fc_creator) {
            self.error = Some(crate::youtube_live::import_disabled().into());
            return;
        }
        let query = input.trim().to_owned();
        if query.is_empty() { return; }
        if query.contains('/') && crate::channel_filter::blocked(&query) {
            self.error = Some(crate::channel_filter::message().into());
            return;
        }
        let id = video_id(&query).map(str::to_owned);
        self.direct = id.is_some();
        if !self.direct && (query.starts_with("https://") || query.starts_with("http://")) {
            self.error = Some(crate::t("Нужна ссылка на конкретный ролик YouTube или запись эфира.").into());
            return;
        }
        self.search = (!self.direct).then(|| query.clone());
        let (tx, rx) = crossbeam_channel::unbounded();
        self.rx = Some(rx);
        self.loading = true;
        let stop = self.stop.clone();
        let ctx = ctx.clone();
        if let Some(id) = &id {
            self.selected = Some(id.clone());
            self.rows = vec![YtVideo { id: id.clone(), title: crate::t("Загружаю данные ролика…").into(),
                url: format!("https://www.youtube.com/watch?v={id}"), ..Default::default() }];
        }
        std::thread::spawn(move || {
            // При вставке ссылки даём дописать адрес, не запуская yt-dlp на каждое изменение.
            if id.is_some() { std::thread::sleep(Duration::from_millis(320)); }
            if stop.load(Ordering::Relaxed) { return; }
            let fetch = |key: &String| {
                if stop.load(Ordering::Relaxed) { return; }
                if let Some(image) = cover(key) {
                    let _ = tx.send(Message::Cover(key.clone(), image));
                    ctx.request_repaint();
                }
            };
            let result = if let Some(key) = &id {
                extra::yt_preview_info(key, &stop).map(|v| vec![v])
            } else {
                extra::yt_search_with_stop(&query, 12, Some(&stop))
            };
            if stop.load(Ordering::Relaxed) { return; }
            let ids: Vec<_> = result.iter().flatten().map(|v| v.id.clone()).collect();
            let _ = tx.send(Message::Videos(result));
            ctx.request_repaint();
            // Do not request a cover until the matching video's metadata is ready.
            extra::par_map(&ids, 3, fetch);
        });
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.rx else { return };
        for event in rx.try_iter() {
            match event {
                Message::Videos(result) => {
                    self.loading = false;
                    match result {
                        Ok(rows) => {
                            if rows.len() == 1 { self.selected = Some(rows[0].id.clone()); }
                            self.rows = rows;
                        }
                        Err(e) => {
                            if crate::channel_filter::is_error(&e) {
                                self.selected = None;
                                self.chat_frame = None;
                                self.rows.clear();
                            }
                            self.error = Some(e);
                            if let Some(v) = self.rows.first_mut() {
                                v.title = crate::t("Не удалось получить данные ролика").into();
                            }
                        }
                    }
                }
                Message::Cover(id, img) => {
                    self.covers.insert(id.clone(), ctx.load_texture(format!("yt_{id}"), img, egui::TextureOptions::LINEAR));
                }
            }
        }
    }

    pub fn loading_chat_frame(&self) -> bool {
        self.chat_frame.is_some()
    }

    pub fn cancel_chat_frame(&mut self) {
        self.chat_frame = None;
    }

    pub fn request_chat_frame(&mut self, ctx: &egui::Context) -> bool {
        if cfg!(fc_creator) || !self.ready() { return false; }
        let Some(url) = self.selected().map(|video| video.url.clone()) else { return false };
        if !self.loading_chat_frame() {
            self.chat_frame = Some(Job::run(ctx, move |stop| extra::yt_frame(&url, stop)));
        }
        true
    }

    pub fn take_chat_frame(&mut self) -> Option<Result<egui::ColorImage, String>> {
        Job::take(&mut self.chat_frame)
    }

    pub fn selected(&self) -> Option<&YtVideo> {
        let key = self.selected.as_ref()?;
        self.rows.iter().find(|row| row.id == *key)
    }

    pub fn ready(&self) -> bool {
        !self.loading && self.error.is_none() && self.selected().is_some()
    }

    pub fn show(&mut self, ui: &mut Ui, p: &Pal, store: &Shared, height: f32) -> Action {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height.max(120.0)), Sense::hover());
        ui.painter().rect_filled(r, CornerRadius::same(12), p.field);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink(8.0)).layout(egui::Layout::top_down(egui::Align::Min)));
        inner.set_clip_rect(r.intersect(ui.clip_rect()));
        if self.rows.is_empty() {
            let (title, hint) = if let Some(e) = self.error.as_deref() { (crate::t("Не удалось найти ролик"), e) }
                else if self.loading { (crate::t("Ищу на YouTube…"), "") }
                else if self.rx.is_some() { (crate::t("Ничего не нашлось"), crate::t("Попробуй другой запрос или вставь ссылку на ролик.")) }
                else { (crate::t("Вставь ссылку или напиши запрос"), crate::t("Здесь появятся превью роликов и найденные клипы.")) };
            w::empty(&mut inner, p, '\u{e4fc}', title, hint);
            return Action::None;
        }
        let mut action = Action::None;
        let single = self.rows.len() == 1;
        egui::ScrollArea::vertical().id_salt(("yt_results", self.generation)).auto_shrink([false, false]).show(&mut inner, |ui| {
            if !single {
                w::label(ui, p, crate::tf!("Найдено роликов — {}", self.rows.len()), w::T_HINT, true);
            }
            for video in &self.rows {
                let selected = self.selected.as_deref() == Some(&video.id);
                let resp = video_card(ui, p, video, self.covers.get(&video.id), single, selected);
                if resp.clicked() && !selected {
                    self.chat_frame = None;
                    self.selected = Some(video.id.clone());
                }
                if resp.double_clicked() && !self.loading {
                    action = Action::Choose(video.url.clone());
                }
            }
            if !single { return; }
            let video = &self.rows[0];
            if let Some(e) = self.error.as_ref() {
                w::wrap(ui, p, e.clone(), w::T_HINT, true);
            }
            let mut found: Vec<_> = store.lock().unwrap().clips.iter().filter(|c| {
                (matches!(c.home(), "YouTube" | "Фильмы") || crate::youtube_live::is(&c.login)) && !c.edited() && video_id(&c.url) == Some(video.id.as_str())
            }).cloned().collect();
            found.sort_by(|a, b| offset(a).unwrap_or(f64::INFINITY).total_cmp(&offset(b).unwrap_or(f64::INFINITY)));
            ui.add_space(4.0);
            if found.is_empty() {
                if video.live {
                    w::wrap(ui,p,crate::t("Нажми «Добавить канал» и подтверди настройки. Моменты из эфира появятся в разделе «Клипы»."), w::T_HINT,true);
                } else if !self.loading && self.error.is_none() {
                    w::label(ui, p, crate::t("Открой видео, чтобы найти моменты, фразу или нарезать его на части."), w::T_HINT, true);
                }
            } else {
                ui.horizontal(|ui| {
                    w::title(ui, p, crate::tf!("Клипы из этого ролика ({})", found.len()), w::T_HEAD);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        w::label(ui, p, crate::t("Нажми на клип, чтобы открыть редактор"), w::T_HINT, true);
                    });
                });
                for (idx, c) in found.iter().enumerate() {
                    if clip_row(ui, p, c, idx) {
                        action = Action::Edit(Box::new(c.clone()));
                    }
                }
            }
        });
        action
    }

    pub fn test_status(&self) -> String {
        format!("роликов {}, обложек {}, загрузка {}, ошибка {}, длина {}, канал {}, просмотры {}",
            self.rows.len(), self.covers.len(), self.loading, self.error.is_some(),
            self.selected().map_or(0, |v| v.length), self.selected().is_some_and(|v| !v.channel.is_empty()),
            self.selected().is_some_and(|v| v.views > 0))
    }

    pub fn offline_test(&mut self, ctx: &egui::Context) -> String {
        let id = "DemoTest_01".to_string();
        let url = format!("https://www.youtube.com/live/{id}");
        self.clear();
        self.direct = true;
        self.selected = Some(id.clone());
        self.rows.push(YtVideo {
            id: id.clone(), title: crate::t("Тестовая запись трансляции — проверка нарезки и таймкодов в FastClipper").into(),
            channel: "FastClipper".into(), length: 60, views: 15400, url: url.clone(), live: false, date:String::new(),
        });
        if let Ok(img) = image::open(crate::store::app_dir().join("preview-test.jpg")) {
            let img = img.to_rgb8();
            let ci = egui::ColorImage::from_rgb([img.width() as usize, img.height() as usize], img.as_raw());
            self.covers.insert(id, ctx.load_texture("yt_test", ci, egui::TextureOptions::LINEAR));
        }
        url
    }
}

pub enum Action {
    None,
    Choose(String),
    Edit(Box<Clip>),
}

fn video_card(ui: &mut Ui, p: &Pal, v: &YtVideo, cover: Option<&egui::TextureHandle>, single: bool, selected: bool) -> egui::Response {
    let width = if single { 224.0 } else { 136.0 };
    let height = width * 9.0 / 16.0;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height + 16.0), Sense::click());
    if !ui.is_rect_visible(r) { return resp; }
    let painter = ui.painter();
    let bg = if !single && selected { p.sel } else if resp.hovered() { p.soft_hover } else { p.soft };
    painter.rect_filled(r, CornerRadius::same(10), bg);
    let thumb = Rect::from_min_size(r.min + vec2(8.0, 8.0), vec2(width, height));
    if let Some(tex) = cover {
        egui::Image::new((tex.id(), thumb.size())).corner_radius(CornerRadius::same(7)).paint_at(ui, thumb);
    } else {
        painter.rect_filled(thumb, CornerRadius::same(7), p.field);
        w::icon_hover_for(ui, thumb.center(), '\u{e4fc}', 26.0, p.muted, resp.id,
            resp.enabled() && (resp.hovered() || resp.has_focus()));
    }
    if v.live || v.length > 0 {
        let time = if v.live { crate::t("В ЭФИРЕ").to_owned() } else { fmt_len(v.length as f64) };
        let galley = painter.layout_no_wrap(time, w::fb(w::T_HINT), Color32::WHITE);
        let size = galley.size() + vec2(10.0, 4.0);
        let rect = Rect::from_min_size(thumb.max - vec2(6.0, 6.0) - size, size);
        painter.rect_filled(rect, CornerRadius::same(4), Color32::from_black_alpha(210));
        painter.galley(rect.min + vec2(5.0, 2.0), galley, Color32::WHITE);
    }
    let x = thumb.right() + 14.0;
    let max_w = r.right() - x - 16.0;
    let center = r.center().y;
    let font = w::fb(if single { 17.0 } else { w::T_TEXT });
    let text = v.title.replace(['\r', '\n'], " ");
    let mut job = egui::text::LayoutJob::simple(text, font, p.text, max_w);
    job.wrap.max_rows = 2;
    let title = painter.layout_job(job);
    let mut meta = Vec::new();
    if !v.channel.is_empty() { meta.push(v.channel.clone()); }
    if v.views > 0 { meta.push(crate::tf!("Просмотры — {}", human(v.views))); }
    let total = title.size().y + if meta.is_empty() { 0.0 } else { 25.0 };
    painter.galley(pos2(x, center - total * 0.5), title, p.text);
    let line = fit_text(painter, &meta.join("    ·    "), w::f(w::T_TEXT), max_w, false);
    painter.text(pos2(x, center + total * 0.5), Align2::LEFT_BOTTOM, line, w::f(w::T_TEXT), p.muted);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&v.title)
}

fn offset(clip: &Clip) -> Option<f64> {
    clip.rest.get("source_offset").or_else(|| clip.rest.get("moment_offset")).and_then(|v| v.as_f64())
}

fn clip_row(ui: &mut Ui, p: &Pal, clip: &Clip, idx: usize) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    if !ui.is_rect_visible(r) { return false; }
    let painter = ui.painter();
    let base_fill = if idx.is_multiple_of(2) { p.stripe } else { p.field };
    let row_fill = if resp.hovered() { p.soft_hover } else { base_fill };
    painter.rect_filled(r, CornerRadius::same(7), row_fill);
    let time = offset(clip).map(crate::app::fmt_offset).unwrap_or_else(|| "—".into());
    let y = r.center().y;
    painter.text(pos2(r.left()+12.0, y), Align2::LEFT_CENTER, crate::tf!("Начало {time}"), w::fb(w::T_TEXT), p.text);
    let name = if clip.is_slice() { clip.title.split(" · ").next().unwrap_or(&clip.title).to_owned() }
        else if clip.why.is_empty() { clip.title.clone() } else { crate::tf!("{} баллов  ·  {}", clip.score, clip.why) };
    let shown = fit_text(painter, &name, w::f(w::T_TEXT), r.width()-300.0, false);
    painter.text(pos2(r.left()+144.0, y), Align2::LEFT_CENTER, shown, w::f(w::T_TEXT), p.text);
    painter.text(pos2(r.right()-51.0, y), Align2::RIGHT_CENTER, crate::tf!("Длина {}", crate::app::media_duration(clip.duration)), w::f(w::T_TEXT), p.muted);
    let tint = if resp.enabled() {
        w::accent_glyph_between(p, p.muted, base_fill, p.soft_hover, row_fill, false)
    } else { p.muted };
    w::icon_hover_for(ui, pos2(r.right()-20.0, y), '\u{e3b4}', 16.0, tint, resp.id,
        resp.enabled() && (resp.hovered() || resp.has_focus()));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(crate::tf!("{}\nНачало {}  ·  Длина {}", clip.title, time, crate::app::media_duration(clip.duration))).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_search_keeps_selection_and_scroll_but_visible_search_refreshes() {
        let mut preview = Preview::default();
        preview.search = Some("third round".into());
        preview.generation = 17;
        preview.loading = true;
        assert!(preview.can_resume_search("third round", false));
        preview.loading = false;
        assert!(!preview.can_resume_search("third round", false), "empty result can be retried");
        preview.rows = (0..10).map(|i| YtVideo { id: format!("video-{i}"), ..Default::default() }).collect();
        preview.selected = Some("video-7".into());
        assert!(preview.can_resume_search("third round", false));
        assert_eq!(preview.selected().unwrap().id, "video-7");
        assert_eq!(preview.generation, 17);
        assert!(!preview.can_resume_search("third round", true));
        assert!(!preview.can_resume_search("next round", false));
        preview.error = Some("offline".into());
        assert!(!preview.can_resume_search("third round", false));
        preview.error = None;
        preview.direct = true;
        assert!(!preview.can_resume_search("third round", false));
        preview.clear();
        assert!(!preview.can_resume_search("third round", false));
    }

    #[test]
    fn blocklist_preview_cancels_a_late_frame_and_cannot_use_a_placeholder() {
        let ctx = egui::Context::default();
        let mut preview = Preview::default();
        let (tx, rx) = crossbeam_channel::bounded(1);
        preview.rx = Some(rx);
        preview.rows.push(YtVideo { id: "example_id1".into(), ..Default::default() });
        preview.selected = Some("example_id1".into());
        preview.loading = true;
        assert!(!preview.request_chat_frame(&ctx));
        preview.chat_frame = Some(Job::run(&ctx, |_| Err("late".into())));
        tx.send(Message::Videos(Err(crate::channel_filter::message().into()))).unwrap();
        preview.poll(&ctx);
        assert!(!preview.ready() && !preview.loading_chat_frame());
        assert!(preview.rows.is_empty() && preview.selected().is_none());
        assert!(preview.take_chat_frame().is_none());
    }

    #[test]
    fn replacing_a_video_cancels_the_frame_and_rejects_late_replies() {
        let ctx = egui::Context::default();
        let mut preview = Preview::default();
        let (go, wait) = crossbeam_channel::bounded(1);
        let (tx, rx) = crossbeam_channel::bounded(1);
        preview.chat_frame = Some(Job::run(&ctx, move |stop| {
            wait.recv().unwrap();
            tx.send(stop.load(Ordering::Relaxed)).unwrap();
            Err("old".into())
        }));
        preview.clear();
        go.send(()).unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(5)).unwrap());
        assert!(preview.take_chat_frame().is_none());
        assert!(!preview.request_chat_frame(&ctx));
    }

    #[cfg(fc_creator)]
    #[test]
    fn creator_preview_does_not_start_a_worker_for_search_or_paste() {
        let ctx = egui::Context::default();
        let mut preview = Preview::default();
        for field in ["a text search", "https://youtu.be/DemoTest_01"] {
            preview.lookup(field, &ctx);
            assert_eq!(preview.error.as_deref(), Some(crate::youtube_live::import_disabled()));
            assert!(preview.rows.is_empty() && preview.rx.is_none() && !preview.loading);
            assert!(!preview.request_chat_frame(&ctx));
        }
    }

    #[cfg(not(fc_creator))]
    #[test]
    #[ignore = "Requires public YouTube access and an isolated APPDATA"]
    fn public_video_card() {
        let out = std::path::PathBuf::from(std::env::var_os("FC_YT_CARD_QA_DIR").expect("Set FC_YT_CARD_QA_DIR"));
        let tools = crate::store::tools_dir();
        assert!(extra::ytdlp_path().is_file() && tools.join("yt-dlp.conf").is_file(), "Prepare the isolated yt-dlp first");
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let mut preview = Preview::default();
        preview.lookup("https://youtu.be/jNQXAC9IVRw", &ctx);
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_secs(65) {
            preview.poll(&ctx);
            if preview.ready() && preview.covers.contains_key("jNQXAC9IVRw") { break; }
            if !preview.loading && preview.error.is_some() { break; }
            std::thread::sleep(Duration::from_millis(80));
        }
        assert!(preview.ready(), "Public metadata unavailable: {:?}", preview.error);
        let video = preview.selected().unwrap();
        assert_eq!(video.id, "jNQXAC9IVRw");
        assert!(!video.title.is_empty() && !video.channel.is_empty() && video.length > 0 && video.views > 0);
        assert!(!video.live && preview.covers.contains_key(&video.id), "Public thumbnail unavailable");
        println!("{} · {} · {} s · {} views", video.title, video.channel, video.length, video.views);
        let store = Arc::new(std::sync::Mutex::new(crate::store::Store { cfg: Default::default(), clips: vec![] }));
        let p = w::palette("dark");
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(820.0, 225.0))), ..Default::default() };
        let mut frame = ctx.run_ui(input, |ui| {
            assert!(matches!(preview.show(ui, &p, &store, 205.0), Action::None));
        });
        let texture_name = |texture: egui::TextureId| match texture {
            egui::TextureId::Managed(id) => format!("managed-{id}"),
            egui::TextureId::User(id) => format!("user-{id}"),
        };
        let mut textures = Vec::new();
        let updates = frame.textures_delta.set.iter().flat_map(|(id, deltas)| deltas.iter().map(move |delta| (*id, delta)));
        for (index, (id, delta)) in updates.enumerate() {
            let egui::ImageData::Color(img) = &delta.image;
            let name = format!("texture-{index}.png");
            let pixels: Vec<_> = img.pixels.iter().flat_map(|p| p.to_array()).collect();
            image::save_buffer(out.join(&name), &pixels, img.size[0] as u32, img.size[1] as u32, image::ColorType::Rgba8).unwrap();
            textures.push(serde_json::json!({"id": texture_name(id), "file": name, "pos": delta.pos}));
        }
        frame.textures_delta.clear();
        let meshes: Vec<_> = ctx.tessellate(frame.shapes, frame.pixels_per_point).into_iter().filter_map(|shape| {
            let egui::epaint::Primitive::Mesh(mesh) = shape.primitive else { return None };
            let clip = shape.clip_rect;
            let vertices: Vec<_> = mesh.vertices.iter().map(|v| (v.pos.x, v.pos.y, v.uv.x, v.uv.y, v.color.to_array())).collect();
            Some(serde_json::json!({"clip": [clip.min.x, clip.min.y, clip.max.x, clip.max.y],
                "texture": texture_name(mesh.texture_id), "vertices": vertices, "indices": mesh.indices}))
        }).collect();
        assert!(meshes.len() > 1, "The preview did not draw both the widget and the thumbnail");
        std::fs::write(out.join("egui-card.json"), serde_json::to_vec(&serde_json::json!({
            "size": [820, 225], "meshes": meshes, "textures": textures,
        })).unwrap()).unwrap();
    }

    #[test]
    fn click_opens_the_matching_fragment() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let mut preview = Preview::default();
        preview.direct = true;
        let id = "DemoTest_01".to_string();
        preview.selected = Some(id.clone());
        preview.rows.push(YtVideo { id, title: "Тест".into(), ..Default::default() });
        let make = |name: &str, id: &str| Clip { source: "YouTube".into(), id: name.into(),
            url: format!("https://youtu.be/{id}"), title: name.into(), ..Default::default() };
        let store = Arc::new(std::sync::Mutex::new(crate::store::Store { cfg: Default::default(),
            clips: vec![make("other", "OtherTest01"), make("part", "DemoTest_01")] }));
        let p = w::palette("dark");
        let mut opened = None;
        let pos = pos2(100.0, 210.0);
        for pressed in [None, Some(true), Some(false)] {
            let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 500.0))), ..Default::default() };
            input.events.push(egui::Event::PointerMoved(pos));
            if let Some(pressed) = pressed {
                input.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
            }
            ctx.run_ui(input, |ui| {
                if let Action::Edit(c) = preview.show(ui, &p, &store, 450.0) { opened = Some(c.id); }
            }).textures_delta.clear();
        }
        assert_eq!(opened.as_deref(), Some("part"));
    }
    #[test]
    fn links_share_a_video_id() {
        for url in ["https://youtube.com/watch?t=3&v=abc-123_XYZ&list=1", "youtu.be/abc-123_XYZ?si=abc",
                    "https://www.youtube.com/live/abc-123_XYZ", "https://m.youtube.com/shorts/abc-123_XYZ#time"] {
            assert_eq!(video_id(url), Some("abc-123_XYZ"));
        }
        for url in ["тест youtube", "notyoutube.com/live/abc-123_XYZ", "youtube.com/@channel", "https://youtube.com/live/short"] {
            assert_eq!(video_id(url), None);
        }
    }
}
