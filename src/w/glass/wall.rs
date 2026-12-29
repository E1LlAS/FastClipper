//! App-owned wallpapers. The background and its refracted image always use
//! the same crop and the same resolution for an entire paint pass.
use super::*;
use egui::TextureHandle;
use std::sync::{Arc, Mutex, OnceLock, mpsc};

const FILTER: egui::TextureOptions =
    egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));

#[derive(Default, Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum Wall {
    #[default]
    DefaultWall,
    Silk,
    Onyx,
    Tide,
    Platinum,
    Graphite,
    Wave,
    Sunset,
    White,
    Black,
}

struct Photo {
    full: &'static [u8],
    instant: &'static [u8],
    small: &'static [u8; 320 * 256 * 4],
    tones: [u8; 2],
}

impl Wall {
    const CHOICES: [Self; 9] = [
        Self::Silk,
        Self::Onyx,
        Self::Tide,
        Self::Platinum,
        Self::Graphite,
        Self::Wave,
        Self::Sunset,
        Self::White,
        Self::Black,
    ];

    pub(crate) fn from_key(key: &str) -> Self {
        Self::CHOICES
            .into_iter()
            .find(|x| x.key() == key)
            .unwrap_or_default()
    }

    fn key(self) -> &'static str {
        match self {
            Self::DefaultWall => "",
            Self::Silk => "silk",
            Self::Onyx => "onyx",
            Self::Tide => "tide",
            Self::Platinum => "platinum",
            Self::Graphite => "graphite",
            Self::Wave => "wave",
            Self::Sunset => "sunset",
            Self::White => "white",
            Self::Black => "black",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::DefaultWall => "",
            Self::Silk => crate::t("Шёлк"),
            Self::Onyx => crate::t("Оникс"),
            Self::Tide => crate::t("Прилив"),
            Self::Platinum => crate::t("Платина"),
            Self::Graphite => crate::t("Графит"),
            Self::Wave => crate::t("Волна"),
            Self::Sunset => crate::t("Закат"),
            Self::White => crate::t("Белый"),
            Self::Black => crate::t("Чёрный"),
        }
    }

    pub(super) fn resolved(self, dark: bool) -> Self {
        match self {
            Self::DefaultWall if dark => Self::Onyx,
            Self::DefaultWall => Self::Silk,
            wall => wall,
        }
    }

    fn photo(self) -> Option<Photo> {
        macro_rules! photo {
            ($name:literal) => {
                Photo {
                    full: include_bytes!(concat!("../../../assets/glass/", $name, ".webp")),
                    instant: include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".rgba.zst")),
                    small: include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".rgba")),
                    tones: *include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".tones")),
                }
            };
        }
        Some(match self {
            Self::Silk => photo!("silk"),
            Self::Onyx => photo!("onyx"),
            Self::Tide => photo!("tide"),
            Self::Platinum => photo!("platinum"),
            Self::Graphite => photo!("graphite"),
            Self::Wave => photo!("wave"),
            Self::Sunset => photo!("sunset"),
            _ => return None,
        })
    }

    /// The 5th and 95th percentiles of the original wallpaper's sRGB luma.
    pub(super) fn tones(self, dark: bool) -> (f32, f32) {
        let wall = self.resolved(dark);
        if let Some(photo) = wall.photo() {
            let [lo, hi] = photo.tones;
            (f32::from(lo) / 255., f32::from(hi) / 255.)
        } else if wall == Self::White {
            (1., 1.)
        } else {
            (0., 0.)
        }
    }

    pub(super) fn thumb(self, dark: bool) -> egui::ColorImage {
        let wall = self.resolved(dark);
        if let Some(photo) = wall.photo() {
            egui::ColorImage::new([320, 256], rgba_pixels(photo.small))
        } else {
            let color = if wall == Self::White {
                Color32::WHITE
            } else {
                Color32::BLACK
            };
            egui::ColorImage::filled([2, 2], color)
        }
    }

    pub(super) fn small(self, ctx: &egui::Context, dark: bool) -> TextureHandle {
        let wall = self.resolved(dark);
        let slot: Arc<OnceLock<TextureHandle>> = visible_slot(ctx, wall);
        slot.get_or_init(|| ctx.load_texture("glass-swatch", wall.thumb(dark), FILTER))
            .clone()
    }
}

// Drop the full-size texture on leaving Glass and the swatches on leaving
// the gallery. Never decode or upload a texture under egui's memory lock.
fn visible_slot<K, T>(ctx: &egui::Context, key: K) -> Arc<T>
where
    K: Copy + Eq + std::hash::Hash + Send + Sync + 'static,
    T: Default + Send + Sync + 'static,
{
    ctx.memory_mut(|m| {
        let cache = m.caches.cache::<egui::cache::FramePublisher<K, Arc<T>>>();
        let state = cache.get(&key).cloned().unwrap_or_default();
        cache.set(key, Arc::clone(&state));
        state
    })
}

// The swatches live only while visible. Keep two real backgrounds (A → B → A)
// for a short return from a different theme, then let egui drop them. Cache
// state belongs to this context, never to the process or a user's profile.
#[derive(Default)]
struct WallCache {
    state: Option<Arc<Mutex<Backdrop>>>,
    touched: Option<std::time::Instant>,
}
impl egui::cache::CacheTrait for WallCache {
    fn update(&mut self) {
        if self.touched.is_some_and(|t| t.elapsed() >= std::time::Duration::from_secs(30)) {
            self.state = None;
            self.touched = None;
        }
    }
    fn len(&self) -> usize {
        usize::from(self.state.is_some())
    }
}
fn backdrops(ctx: &egui::Context) -> Arc<Mutex<Backdrop>> {
    ctx.memory_mut(|m| {
        let cache = m.caches.cache::<WallCache>();
        cache.touched = Some(std::time::Instant::now());
        Arc::clone(cache.state.get_or_insert_with(Default::default))
    })
}

struct Material {
    key: Wall,
    texture: TextureHandle,
    sharp: bool,
}
#[derive(Default)]
struct Backdrop {
    recent: Vec<Material>,
    pending: Option<(Wall, mpsc::Receiver<egui::ColorImage>)>,
    failed: Option<Wall>,
    pass: Option<(egui::ViewportId, u64, Wall, Room)>,
}
// WebP decoder bytes and static include_bytes! blobs may start on a
// one-byte boundary. Color32 is four-byte aligned, so do not type-pun
// their backing store. Always provide native, aligned output storage.
fn rgba_pixels(bytes: &[u8]) -> Vec<Color32> {
    if let Ok(aligned) = bytemuck::try_cast_slice::<u8,Color32>(bytes) {
        return aligned.to_vec();
    }
    let mut pixels = vec![Color32::TRANSPARENT; bytes.len()/4];
    bytemuck::cast_slice_mut::<Color32,u8>(&mut pixels).copy_from_slice(bytes);
    pixels
}

impl Photo {
    // Decompress directly into egui's buffer. No pixel loop on the UI thread.
    fn first_frame(&self) -> Option<egui::ColorImage> {
        let mut pixels = vec![Color32::TRANSPARENT; 1280 * 1024];
        let count = zstd::bulk::decompress_to_buffer(self.instant, bytemuck::cast_slice_mut::<Color32,u8>(&mut pixels)).ok()?;
        (count == pixels.len() * 4).then(|| egui::ColorImage::new([1280,1024], pixels))
    }

    fn detail(&self, limit: u32) -> Option<egui::ColorImage> {
        let im = image::load_from_memory_with_format(self.full, image::ImageFormat::WebP).ok()?;
        let buf = if im.width().max(im.height()) > limit {
            im.resize(limit, limit, image::imageops::FilterType::Lanczos3)
        } else {
            im
        }.into_rgba8();
        let size = [buf.width() as usize, buf.height() as usize];
        Some(egui::ColorImage::new(size,rgba_pixels(buf.as_raw())))
    }
}

impl Backdrop {
    fn poll(&mut self, ctx: &egui::Context, wall: Wall) {
        let Some((pending, rx)) = &self.pending else { return };
        match rx.try_recv() {
            Ok(image) => {
                // A stale task cannot display or evict the user's new choice.
                if *pending == wall && let Some(entry) = self.recent.iter_mut().find(|e| e.key == wall) {
                    entry.texture = ctx.load_texture("glass-detail", image, FILTER);
                    entry.sharp = true;
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => self.failed = Some(*pending),
            Err(mpsc::TryRecvError::Empty) => return,
        }
        self.pending = None;
    }

    fn show(&mut self, ctx: &egui::Context, wall: Wall, rect: Rect, dark: bool) -> Room {
        self.poll(ctx, wall);
        let Some(photo) = wall.photo() else {
            return Room::cover(rect, &wall.small(ctx, dark));
        };
        let limit = ctx.input(|i| i.max_texture_side) as u32;
        if let Some(i) = self.recent.iter().position(|m| m.key == wall) {
            self.recent.swap(0, i);
        } else {
            // The chosen image and all lenses use its filtered mip immediately,
            // even while a previous click is still being decoded in the worker.
            let first = (limit >= 1280).then(|| photo.first_frame()).flatten();
            let ready = first.is_some() && limit == 1280;
            let texture = if let Some(image) = first {
                ctx.load_texture("glass-first-frame", image, FILTER)
            } else {
                // This path is only for legacy GPUs with a very small texture limit.
                wall.small(ctx, dark)
            };
            self.recent.truncate(1);
            self.recent.insert(0, Material { key:wall, texture, sharp:ready });
        }
        if !self.recent[0].sharp && self.pending.is_none() && self.failed != Some(wall) {
            let update = ctx.clone();
            let (tx, rx) = mpsc::sync_channel(1);
            let task = std::thread::Builder::new()
                .name("glass-wall".into())
                .spawn(move || {
                    if let Some(image) = photo.detail(limit) {
                        let _ = tx.send(image);
                    }
                    drop(tx);
                    update.request_repaint();
                });
            if task.is_ok() {
                self.pending = Some((wall, rx))
            } else {
                self.failed = Some(wall)
            }
        }
        Room::cover(rect, &self.recent[0].texture)
    }
}

impl Room {
    pub(super) fn new(ctx: &egui::Context, p: &Pal) -> Self {
        let state = backdrops(ctx);
        let wall = p.glass_wall.resolved(p.dark);
        let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
        let viewport = ctx.viewport_id();
        let pass = ctx.cumulative_pass_nr_for(viewport);
        if let Some((view, last, active, room)) = state.pass
            && view == viewport
            && last == pass
            && wall == active
        {
            return room;
        }
        let room = state.show(ctx, wall, ctx.viewport_rect(), p.dark);
        state.pass = Some((viewport, pass, wall, room));
        room
    }

    pub(super) fn cover(rect: Rect, handle: &TextureHandle) -> Self {
        let pixels = handle.size_vec2();
        let scale = (rect.width() / pixels.x)
            .max(rect.height() / pixels.y)
            .max(f32::EPSILON);
        let extent = pixels * scale;
        Self {
            texture: handle.id(),
            pixels,
            origin: rect.center() - extent * 0.5,
            extent,
        }
    }

    fn sample(self, painter: &egui::Painter, rect: Rect, radius: u8) {
        let uv = Rect::from_min_max(self.uv(rect.min), self.uv(rect.max));
        painter.add(
            egui::epaint::RectShape::filled(rect, radius, Color32::WHITE)
                .with_texture(self.texture, uv),
        );
    }
}

pub(crate) fn wall_picker(ui: &mut Ui, p: &Pal, key: &mut String) -> bool {
    let value = Wall::from_key(key);
    let active = value.resolved(p.dark);
    let mut next = value;
    let available = ui.available_width();
    let gap = ui.spacing().item_spacing.x;
    let inline = available - 140. - gap;
    let stacked = inline < 320.;
    let strip = if stacked { available } else { inline };
    let between = if strip < 320. { 2. } else { 4. };
    let width = ((strip + between) / Wall::CHOICES.len() as f32 - between)
        .floor()
        .clamp(26., 43.);
    let size = vec2(width, (width * 0.8 + 5.).round().max(30.));
    let samples = |ui: &mut Ui, next: &mut Wall| {
        ui.spacing_mut().item_spacing.x = between;
        for wall in Wall::CHOICES {
            let (r, resp) = ui.allocate_exact_size(size, Sense::click());
            let on = wall == active;
            resp.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::RadioButton, resp.enabled(), on, wall.name())
            });
            if ui.is_rect_visible(r) {
                let paint = ui.painter();
                let focus = resp.has_focus() && !resp.hovered();
                let inset = if resp.hovered() || focus { 1. } else { 2. };
                let tile =
                    Rect::from_min_max(r.min + vec2(inset, 3. + inset), r.max - vec2(inset, 3. + inset));
                Room::cover(tile, &wall.small(ui.ctx(), p.dark)).sample(paint, tile, 7);
                if on || focus {
                    paint.rect_stroke(tile.expand(1.5), 8,
                        Stroke::new(if focus {1.8} else {1.35}, p.text), StrokeKind::Inside);
                }
            }
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(wall.name())
                .clicked()
            {
                *next = wall;
            }
        }
    };
    ui.horizontal(|ui| {
        super::super::form_label(ui, p, "Фон", 140., false);
        if !stacked {
            samples(ui, &mut next);
            ui.spacing_mut().item_spacing.x = gap;
        }
    });
    if stacked {
        ui.horizontal_wrapped(|ui| samples(ui, &mut next));
    }
    if next == value {
        return false;
    }
    *key = next.key().to_owned();
    true
}

/// A live, unlabelled sample: both pieces share the miniature's own
/// optical coordinates, even while the application is in a flat theme.
pub(in crate::w) fn preview(ui: &Ui, p: &Pal, wall: Wall, rect: Rect, resp: &Response) {
    if !ui.is_rect_visible(rect) || !rect.is_positive() { return; }
    let area = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    let mut skin=*p;
    skin.glass_wall=wall;
    let room=Room::cover(rect,&wall.small(ui.ctx(),p.dark));
    room.sample(&area,rect,9);
    let height=(rect.height()*0.49).min(rect.width()/4.26).min(42.);
    let gap=(height*0.19).min(8.);
    let width=height*2.35;
    let left=rect.center().x-(width+gap+height)*0.5;
    let cy=rect.center().y;
    let prism=Rect::from_center_size(pos2(left+width*0.5,cy),vec2(width,height));
    let globe=Rect::from_center_size(pos2(left+width+gap+height*0.5,cy),Vec2::splat(height));
    for r in [prism,globe] {
        let optical=Optical::read(ui,resp,r);
        let sample=r.expand(0.7*optical.flow[2]-0.45*optical.motion[1]);
        area.add(Face::Button.in_room(&area,&skin,sample,sample.height()*0.5,optical,Some(room)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chosen_photo_in_first_pass_refines_atomically_and_survives_theme_switch() {
        let ctx = egui::Context::default();
        let p = palette(true);
        let mut initial = None;
        ctx.run_ui(Default::default(), |ui| {
            let slot = backdrops(ui.ctx());
            let (tx, rx) = mpsc::sync_channel(1);
            slot.lock().unwrap().pending = Some((Wall::Onyx, rx));
            let room = Room::new(ui.ctx(), &p);
            assert_eq!(room.pixels, vec2(1280.,1024.));
            tx.send(egui::ColorImage::filled([1600, 1280], Color32::GRAY)).unwrap();
            assert_eq!(Room::new(ui.ctx(), &p).texture, room.texture);
            initial = Some(room);
        }).textures_delta.clear();
        let initial = initial.unwrap();
        let mut sharp = None;
        ctx.run_ui(Default::default(), |ui| {
            let room = Room::new(ui.ctx(), &p);
            assert_ne!(initial.texture, room.texture);
            assert_eq!(room.pixels, vec2(1600., 1280.));
            let viewport = ui.ctx().viewport_rect();
            let area = Rect::from_min_size(room.origin, room.extent);
            assert!(area.contains_rect(viewport));
            assert_eq!(area.center(), viewport.center());
            sharp = Some(room.texture);
        }).textures_delta.clear();
        let sharp = sharp.unwrap();
        let manager = ctx.tex_manager();
        assert!(manager.read().meta(initial.texture).is_none());
        assert_eq!(manager.read().meta(sharp).unwrap().options, FILTER);
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        ctx.run_ui(Default::default(), |ui| {
            assert_eq!(Room::new(ui.ctx(), &p).texture, sharp);
            ui.ctx().memory_mut(|m| {
                m.caches.cache::<WallCache>().touched = Some(std::time::Instant::now()-std::time::Duration::from_secs(31));
            });
        }).textures_delta.clear();
        assert!(manager.read().meta(sharp).is_none());
    }

    #[test]
    fn rapid_switch_never_shows_old_or_swatch_and_cache_is_bounded() {
        let ctx = egui::Context::default();
        ctx.run_ui(Default::default(), |ui| {
            let mut state = Backdrop::default();
            let (tx, rx) = mpsc::sync_channel(1);
            state.pending = Some((Wall::Wave, rx));
            let rect = ui.ctx().viewport_rect();
            let at = std::time::Instant::now();
            let a = state.show(ui.ctx(), Wall::Wave, rect, true);
            let b = state.show(ui.ctx(), Wall::Sunset, rect, true);
            assert_ne!(a.texture, b.texture);
            assert_eq!(a.pixels, vec2(1280., 1024.));
            assert_eq!(b.pixels, a.pixels);
            assert_eq!(a.texture, state.show(ui.ctx(), Wall::Wave, rect, false).texture);
            for wall in Wall::CHOICES {
                let t = std::time::Instant::now();
                let room = state.show(ui.ctx(), wall, rect, false);
                eprintln!("{:?} cold/return {} microseconds", wall, t.elapsed().as_micros());
                assert_eq!(room.pixels, if wall.photo().is_some() { a.pixels } else { Vec2::splat(2.) });
                assert!(state.recent.len() <= 2);
            }
            eprintln!("gallery pass total {:?}", at.elapsed());
            tx.send(egui::ColorImage::filled([800,640],Color32::GRAY)).unwrap();
            let room = state.show(ui.ctx(), Wall::White, rect, false);
            assert_eq!(room.texture, Wall::White.small(ui.ctx(), false).id());
            assert!(state.pending.is_none());
            assert!(!state.recent.iter().any(|e| e.sharp));
        }).textures_delta.clear();
    }

    #[test]
    fn unaligned_wallpaper_blob_and_aligned_pixels_are_identical() {
        let bytes=[76,145,199,255,37,9,25,255];
        for offset in 0..4 {
            let mut raw = [0u8;12];
            raw[offset..offset+8].copy_from_slice(&bytes);
            let aligned=rgba_pixels(&raw[offset..offset+8]);
            assert_eq!(aligned,[Color32::from_rgb(76,145,199),Color32::from_rgb(37,9,25)]);
        }
    }

    #[test]
    fn every_intermediate_mip_is_opaque_and_matches_the_named_wallpaper() {
        for wall in Wall::CHOICES {
            if matches!(wall, Wall::White | Wall::Black) { continue; }
            let photo = wall.photo().unwrap();
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("assets/glass").join(format!("{}.webp", wall.key()));
            let source = std::fs::read(path).unwrap();
            assert!(photo.full == source.as_slice(), "{wall:?} has the wrong full image");
            let rgb = image::load_from_memory_with_format(&source, image::ImageFormat::WebP)
                .unwrap().into_rgb8();
            // Both levels are independently filtered from the original. For
            // 2160×1728 the source footprints do not align in 4×4 mip blocks.
            for (w, h, actual) in [
                (320, 256, wall.thumb(true)),
                (1280, 1024, photo.first_frame().unwrap()),
            ] {
                assert_eq!(actual.size, [w as usize, h as usize], "{wall:?}");
                let expected = image::imageops::thumbnail(&rgb, w, h);
                let expected = image::DynamicImage::ImageRgb8(expected).into_rgba8();
                let bytes: &[u8] = bytemuck::cast_slice(&actual.pixels);
                // Exact RGBA equality also checks every alpha byte is 255.
                assert!(bytes == expected.as_raw().as_slice(), "{wall:?} {w}×{h} differs from source");
            }
        }
    }
}
