//! Предпросмотр «Что получится». Порядок слоёв общий для рендера и выбора мышью.
use super::*;
use crate::blur_preview::Op;

type HitBoxes = [(Layer, Rect)];
type Sample = (egui::TextureId, Rect, Arc<RgbaImage>);

#[derive(Default)]
struct Layers {
    boxes: Vec<(Layer, Rect)>,
    ops: Vec<Op>,
    images: HashMap<usize, egui::TextureId>,
    active_blurs: Vec<usize>,
    sample: Option<Sample>,
}

impl Layers {
    fn image(&mut self, id: egui::TextureId, rect: Rect, rgba: Arc<RgbaImage>, alpha: f32) {
        self.images.insert(self.ops.len(), id);
        self.ops.push(Op::Image { rect, rgba, alpha });
    }
}

/// Время исходника, итоговой дорожки и вставок с собственными паузами различается.
struct FrameTime {
    source: f64,
    output: f64,
    playing: bool,
    during_hold: bool,
    banners: Vec<Option<f64>>,
}

#[test]
fn caption_translation_preview_cache_tracks_output_size_at_fixed_viewport() {
    let mut ed = super::censor_ui_tests::editor();
    ed.e.size = (320, 180);
    ed.e.set_framing("wide");
    ed.e.caption_language = "en".into();
    ed.e.caption_mode = edit::CaptionMode::Both;
    ed.e.sub.font = paint::available().into_iter()
        .find(|name| paint::font(name).is_some()).expect("readable font");
    ed.e.sub.size = 18.;
    ed.e.sub.plate = false;
    ed.e.sub.anim = "Без анимации".into();
    ed.e.subs.push(Phrase {
        speaker: 0, t0: 0., t1: 2., text: "LIVE".into(),
        translation: Some(subs::Translation {
            source: "LIVE".into(), text: "On air".into(), language: "en".into(), manual: false,
        }),
    });
    let draw = |ed: &mut EditorUi| {
        let time = FrameTime {
            source: 1., output: 1., playing: false, during_hold: false, banners: vec![],
        };
        let mut layers = Layers::default();
        ed.add_subtitle_layer(&mut layers, Rect::from_min_size(pos2(0., 0.), vec2(640., 360.)), &time);
        let Some(Op::Image { rgba, .. }) = layers.ops.into_iter().next() else {
            panic!("missing subtitle layer");
        };
        rgba
    };
    assert_eq!(ed.e.out_size(), (1920, 1080));
    let wide = draw(&mut ed);
    let text = ed.e.sub_text(&ed.e.subs[0]);
    let wide_px = ed.e.sub_px(&text, 1080);
    ed.e.set_framing("frame");
    assert_eq!(ed.e.out_size(), (320, 180));
    let frame_px = ed.e.sub_px(&text, 1080);
    assert!(frame_px > wide_px + 1. && wide_px > 0.);
    let cue = &ed.e.subs[0];
    let expected = ed.e.sub_image(cue, 1080, ed.e.sub_state(cue, None));
    assert!(wide.as_ref() != &expected);
    assert!(draw(&mut ed).as_ref() == &expected,
        "cached wide captions at {wide_px}px, expected the new layout at {frame_px}px");
    ed.e.set_framing("wide");
    assert!(draw(&mut ed) == wide);
}

#[derive(Default)]
struct DividerHit {
    handling: bool,
    hovered: bool,
}

fn image_uv() -> Rect {
    Rect::from_min_max(pos2(0., 0.), pos2(1., 1.))
}
fn frame_rect(r: Rect, q: [f32; 4]) -> Rect {
    Rect::from_min_max(r.min + vec2(q[0], q[1]), r.min + vec2(q[2], q[3]))
}
fn banner_corners(rect: Rect) -> [Pos2; 4] {
    [
        rect.left_top(),
        rect.right_top(),
        rect.left_bottom(),
        rect.right_bottom(),
    ]
}
fn hits_corner(q: Pos2, pointer: Pos2) -> bool {
    (q.x - pointer.x).abs() <= 9.0 && (q.y - pointer.y).abs() <= 9.0
}
fn on_banner_corner(b: Rect, pointer: Pos2) -> bool {
    banner_corners(b).into_iter().any(|q| hits_corner(q, pointer))
}

impl EditorUi {
    pub(super) fn result_view(&mut self, ui: &mut Ui, p: &Pal, r: Rect, resp: &egui::Response) {
        let painter = ui.painter_at(r);
        painter.rect_filled(r, CornerRadius::same(8), Color32::BLACK);
        if self.frame_tex.is_none() && !self.e.studio.needs_frames() {
            self.first_frame_status(&painter, r);
        }
        let Some(pos) = self.studio_preview(ui, p, r, self.player.now_pos()) else {
            return;
        };
        self.draw_base_frame(&painter, p, r, pos);
        let time = self.frame_time(pos);
        let layers = self.collect_layers(r, &time);
        self.draw_layers(&painter, r, &layers, pos);
        self.screen.guides.paint(&painter, p, r);
        if self.preview_only() {
            return;
        }
        if self.picking_bg.is_some_and(|i| self.sel_banner() == Some(i)) {
            self.pick_banner_color(ui, r, resp, layers.sample);
            return;
        }
        if self.tool == BLUR_TOOL && self.time_sel.is_none() {
            if self.studio.private_edit {
                self.private_canvas(ui, p, r, resp, pos);
            } else {
                self.blur_canvas(ui, p, r, resp, &layers.active_blurs);
            }
            return;
        }
        if !time.playing {
            self.draw_selection(&painter, p, resp, &layers.boxes);
        }
        let divider = self.frame_dividers(ui, p, r, resp, &layers.boxes, time.playing);
        if !divider.handling && (resp.drag_started() || resp.clicked()) {
            self.begin_canvas_drag(ui, r, resp, &layers.boxes);
        }
        self.update_canvas_drag(ui, p, r, resp);
        if resp.hovered() && !divider.hovered {
            self.hover_canvas(ui, p, r, resp, &layers.boxes);
        }
    }

    fn draw_base_frame(&mut self, pnt: &egui::Painter, p: &Pal, r: Rect, pos: f64) {
        let (w, h) = (r.width(), r.height());
        let mut frame_index = 0;
        if !self.e.studio.needs_frames() {
            for (dst, src) in self.e.regions_at(w, h, pos) {
                let d = frame_rect(r, dst);
                match src {
                    Src::Frame(uv) => {
                        if let Some(t) = &self.frame_tex {
                            let source = Rect::from_min_max(pos2(uv[0], uv[1]), pos2(uv[2], uv[3]));
                            frame_ui::paint(
                                &pnt.with_clip_rect(self.placement_area(r)),
                                t.id(),
                                d,
                                source,
                                self.e.shape_at(frame_index, pos),
                            );
                        }
                        frame_index += 1;
                    }
                    Src::Mirror(_) | Src::Backdrop(..) | Src::Blur => {
                        let frame_index = if let Src::Backdrop(i, _) = src {
                            i
                        } else {
                            frame_index
                        };
                        if let Some(frame) = &self.frame_img {
                            let (uv, mirror) = match src {
                                Src::Mirror(uv) | Src::Backdrop(_, uv) => (uv, true),
                                _ => (
                                    self.e.crop_at(pos).unwrap_or([0., 0., 1., 1.]).map(|v| v as f32),
                                    false,
                                ),
                            };
                            if self.frame_blurs.len() <= frame_index {
                                self.frame_blurs.resize_with(frame_index + 1, Default::default);
                            }
                            self.frame_blurs[frame_index].paint(pnt, frame, d, uv, mirror);
                            if self.e.shape_at(frame_index, pos).dim_backdrop() {
                                pnt.rect_filled(d, 0., Color32::from_black_alpha(36));
                            }
                        }
                    }
                    Src::Stock(uv) => {
                        if let Some(t) = &self.stock_tex {
                            pnt.image(
                                t.id(),
                                d,
                                Rect::from_min_max(pos2(uv[0], uv[1]), pos2(uv[2], uv[3])),
                                Color32::WHITE,
                            );
                        }
                    }
                    Src::Black => {}
                }
            }
        }
        if !self.preview_only() && self.e.has_sdvg() && self.e.layer == Some(Layer::Sdvg) {
            let (y0, y1) = self.e.sdvg_box(h);
            frame_stroke(
                pnt,
                Rect::from_min_max(pos2(r.left(), r.top() + y0), pos2(r.right(), r.top() + y1)),
                p.accent,
                2.0,
            );
        }
    }

    fn frame_time(&mut self, pos: f64) -> FrameTime {
        let rel = pos - self.e.a;
        let playing = self.watching();
        let hold = self.bn_hold.map(|hold| (hold.index, hold.time(self.e.speed)));
        // когда и сколько уже идёт баннер i; None — сейчас его в клипе нет. Баннер с остановкой идёт,
        // только пока клип ради него стоит: клип после остановки едет дальше уже без него
        let output_time = if self.e.studio.needs_frames() && hold.is_none() && self.scrub.is_none() {
            self.e.mapped_time(rel)
        } else {
            self.timeline_position() - self.e.a - (rel - self.e.cm(rel))
        };
        let times: Vec<_> = self
            .e
            .banners
            .iter()
            .enumerate()
            .map(|(i, b)| {
                if b.t >= self.e.span() || self.e.cut_inside(b.t) {
                    return None;
                }
                if b.pause {
                    match hold {
                        Some((j, k)) if j == i => Some(k),
                        Some(_) => None,
                        None => {
                            let time = output_time - (self.e.cm(b.t) + self.e.shift(i));
                            (!playing && time >= -1e-8 && time < b.d - 1e-8).then_some(time.max(0.))
                        }
                    }
                } else {
                    let time = output_time - (self.e.cm(b.t) + self.e.shift(i));
                    (0.0..b.d).contains(&time).then_some(time)
                }
            })
            .collect();
        self.banner_previews
            .retain(|&i, _| times.get(i).is_some_and(Option::is_some) && self.e.banners[i].video);
        FrameTime {
            source: pos,
            output: output_time,
            playing,
            during_hold: hold.is_some(),
            banners: times,
        }
    }

    fn collect_layers(&mut self, r: Rect, time: &FrameTime) -> Layers {
        let mut layers = Layers::default();
        let output_time = time.output;
        // Рисуем от нижней строки к верхней. Позиция эффекта в этом же списке
        // определяет, какие именно пиксели надо размыть до наложения следующего слоя.
        for track in self.e.video_tracks().into_iter().rev() {
            match track {
                VideoTrack::Blur(i) => {
                    let b = &self.e.blurs[i];
                    let time = Timing {
                        at: b.at,
                        length: b.length,
                    };
                    if time.active(&self.e, output_time) {
                        layers.active_blurs.push(i);
                        layers.ops.push(Op::RegionAt(i, output_time));
                    }
                }

                VideoTrack::Banner(i) => self.add_banner_layer(&mut layers, r, time, i),
                VideoTrack::Text(i) => self.add_text_layer(&mut layers, r, time, i),
                VideoTrack::Subs => self.add_subtitle_layer(&mut layers, r, time),
            }
        }
        let shield = &self.e.studio.privacy;
        for mask in &shield.areas {
            if let Some(rect) = mask.active(time.source) {
                layers.ops.push(Op::Privacy(rect, shield.style, shield.strength));
            }
        }
        layers
    }

    fn add_banner_layer(&mut self, layers: &mut Layers, r: Rect, time: &FrameTime, i: usize) {
        let (w, h) = (r.width(), r.height());
        let playing = time.playing;
        let Some(at) = time.banners[i] else {
            return;
        };
        let mut bn = self.e.banners[i].clone();
        if self.picking_bg == Some(i) {
            bn.chroma = None;
        }
        use edit::studio::keys::{Param, Target};
        let target = Target::Banner(i);
        bn.x += self.e.studio.value(target, Param::X, at, 0.) / 100.;
        bn.y += self.e.studio.value(target, Param::Y, at, 0.) / 100.;
        let bw = bn.w as f32 * w;
        let bh = bw / bn.aspect.max(0.01) as f32;
        let c = pos2(r.left() + bn.x as f32 * w, r.top() + bn.y as f32 * h);
        let br = Rect::from_center_size(c, vec2(bw, bh));
        layers.boxes.push((Layer::Banner(i), br));
        if bn.blur && bn.pause {
            layers.ops.push(Op::Full);
        }
        let Some(media) = self.previews.banner(&self.ctx, &bn.path) else {
            self.banner_previews.remove(&i);
            return;
        };
        let frame = if bn.video {
            self.banner_previews.entry(i).or_default().update(
                &self.ctx,
                &bn,
                &media,
                at,
                playing,
                self.e.speed,
            )
        } else {
            None
        };
        let id = frame.or_else(|| {
            let key = if let Some(ck) = bn.chroma {
                let prefix = format!("keyed:{i}:");
                let key = format!("{prefix}{ck:?}:{}", media.token);
                self.textures
                    .retain(|name, _| name == &key || !name.starts_with(&prefix));
                key
            } else {
                format!("banner:{}", media.token)
            };
            tex_in(&self.ctx, &mut self.textures, &key, || {
                let mut pixels = (*media.frame.pixels).clone();
                if let Some(ck) = bn.chroma {
                    ck.apply(pixels.as_mut());
                }
                Some(pixels)
            })
            .map(|(id, _, rgba)| (id, rgba))
        });
        if let Some((id, rgba)) = id {
            // появление во время игры выбранной анимацией, как в сохранённом клипе
            let mut br2 = br;
            let mut alpha = 1.0f32;
            if playing || time.during_hold || self.e.studio.tracks.iter().any(|t| t.target == target) {
                let k = at;
                let (dx, dy, a, s) = edit::banner_at(&bn.anim, &bn.out, k, bn.d - k);
                let ex = if dx > 0.0 {
                    (r.right() - br.left()) * dx as f32
                } else {
                    0.0
                };
                let ey = if dy > 0.0 {
                    (r.bottom() - br.top()) * dy as f32
                } else {
                    (br.bottom() - r.top()) * dy as f32
                };
                br2 = Rect::from_center_size(br.center() + vec2(ex, ey), br.size() * s as f32);
                alpha = a as f32;
            }

            if self.picking_bg == Some(i) {
                layers.sample = Some((id, br2, rgba.clone()));
            }
            layers.image(id, br2, rgba, alpha);
        }
    }

    fn add_text_layer(&mut self, layers: &mut Layers, r: Rect, frame: &FrameTime, i: usize) {
        let (w, h) = (r.width(), r.height());
        let (ow, oh) = self.e.out_size();
        let output_time = frame.output;
        let playing = frame.playing;
        let t = &self.e.texts[i];
        let time = Timing {
            at: t.at,
            length: t.length,
        };
        if !time.active(&self.e, output_time) {
            return;
        }
        let (a, b) = time.bounds(self.e.span());
        let start = self.e.mapped_time(a);
        let elapsed = output_time - start + (-t.at).max(0.);
        let duration = self.e.mapped_time(b) - start + (-t.at).max(0.);
        let st = if playing
            || self
                .e
                .studio
                .tracks
                .iter()
                .any(|track| track.target == edit::studio::keys::Target::Label(i))
            || (t.out != edit::TEXT_OUTS[0] && duration - elapsed < edit::TEXT_IN.min(duration * 0.4))
        {
            t.state(elapsed, duration)
        } else {
            Some(edit::TextSt::REST)
        };
        let Some(st) = st else { return };
        let mut st = self.e.studio.label(i, elapsed, st);
        let mut key = format!(
            "text:{:?}:{:?}:{}:{}:{ow}:{oh}:{}",
            t.text, t.font, t.size, t.color, st.chars
        );
        if let Some(chat) = &t.chat {
            let (schedule, encoded, _) = self.e.chat_schedule(chat, t.at);
            let Some(mask) = schedule.mask(output_time) else {return;};
            st.chat_mask = mask & encoded;
            if st.chat_mask == 0 {return;}
            key.push_str(&format!(":chat:{}:{chat:?}",st.chat_mask));
        }
        if let Some((id, _, rgba)) = tex_in(&self.ctx, &mut self.textures, &key, || t.overlay_image(ow, oh, st))
        {
            let (x, y, tw, th) = t.placement((ow, oh), rgba.dimensions(), st);
            let (kx, ky) = (w / ow as f32, h / oh as f32);
            let tr = Rect::from_min_size(
                r.min + vec2(x as f32 * kx, y as f32 * ky),
                vec2(tw as f32 * kx, th as f32 * ky),
            );

            layers.image(id, tr, rgba, st.alpha);
            layers.boxes.push((
                Layer::Text(i),
                tr.shrink((6. * kx).min(tr.height().min(tr.width()) * 0.2)),
            ));
        }
    }

    fn add_subtitle_layer(&mut self, layers: &mut Layers, r: Rect, time: &FrameTime) {
        let (w, h) = (r.width(), r.height());
        let pos = time.source;
        let playing = time.playing;
        let Some(ph) = self.e.sub_at(pos).cloned() else {
            return;
        };
        let moving = playing || edit::sub_words_anim(&self.e.sub.anim);
        let st = self
            .e
            .sub_state(&ph, if moving { Some(pos - ph.t0) } else { None });
        let sw = (w * 2.0).clamp(200.0, 1080.0) as u32;
        let s = &self.e.sub;
        // The layout is fitted at export resolution even when the viewport
        // keeps the same width, e.g. switching from 16:9 to a 320×180 source.
        let key = format!("sub:{:?}:{:?}:{s:?}:{:?}:{sw}:{}:{}",
            self.e.out_size(), self.e.caption_mode, st.key(),
            self.e.caption_color(ph.speaker), self.e.sub_text(&ph));
        if let Some((id, sz, rgba)) = tex_in(&self.ctx, &mut self.textures, &key, || {
            Some(self.e.sub_image(&ph, sw, st))
        }) {
            let k = w / sw as f32;
            let shh = sz[1] as f32 * k;
            let y = (self.e.sub.y as f32 * h - shh / 2.0).clamp(0.0, (h - shh).max(0.0));
            let sr = Rect::from_min_size(pos2(r.left(), r.top() + y), vec2(w, shh));

            layers.image(id, sr, rgba, 1.);
            layers
                .boxes
                .push((Layer::Subs, sr.shrink2(vec2(w * 0.1, shh * 0.25))));
        }
    }

    fn draw_layers(&mut self, pnt: &egui::Painter, r: Rect, layers: &Layers, pos: f64) {
        let full = image_uv();
        let ops = &layers.ops;
        let images = &layers.images;
        let base = if self.e.studio.needs_frames() {
            self.studio.preview.image.as_ref()
        } else {
            self.frame_img.as_ref()
        };
        let patches = match (base, ops.iter().rposition(|op| !matches!(op, Op::Image { .. }))) {
            (Some(frame), Some(last)) => self.blur_preview.paint_ordered_at(
                pnt,
                r,
                &self.e,
                frame,
                self.stock_img.as_ref(),
                &ops[..=last],
                Some(pos),
            ),
            _ => vec![],
        };
        let mut patches = patches.into_iter().peekable();
        for (index, op) in ops.iter().enumerate() {
            if let Op::Image { rect, alpha, .. } = op {
                if let Some(id) = images.get(&index) {
                    pnt.image(
                        *id,
                        *rect,
                        full,
                        Color32::from_white_alpha((alpha.clamp(0., 1.) * 255.) as u8),
                    );
                }
            } else if patches.peek().is_some_and(|patch| patch.0 == index)
                && let Some((_, id, dst)) = patches.next() {
                pnt.image(id, dst, full, Color32::WHITE);
                }
        }
    }

    fn pick_banner_color(&mut self, ui: &mut Ui, r: Rect, resp: &egui::Response, sample: Option<Sample>) {
        let full = image_uv();
        let Some(i) = self.picking_bg else {
            return;
        };
        let pnt = ui.painter_at(r);
        if let Some((id, rect, pixels)) = sample {
            // Pick the selected layer even if another overlay covers it.
            pnt.image(id, rect, full, Color32::WHITE);
            if let Some(pos) = resp.hover_pos().filter(|pos| r.contains(*pos)) {
                if let Some(rgb) = sample_banner(&pixels, rect, pos) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                    let swatch = pos + vec2(if pos.x > r.center().x { -20. } else { 20. }, 0.);
                    pnt.circle_filled(swatch, 9., Color32::BLACK);
                    pnt.circle_filled(swatch, 8., Color32::WHITE);
                    pnt.circle_filled(swatch, 6., Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
                    if resp.clicked() {
                        self.commit_step();
                        self.e.banners[i]
                            .chroma
                            .get_or_insert_with(Default::default)
                            .color = rgb;
                        self.picking_bg = None;
                        self.commit_step();
                        ui.ctx().request_repaint();
                    }
                } else {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
                }
            }
        }
    }

    fn draw_selection(&self, pnt: &egui::Painter, p: &Pal, resp: &egui::Response, boxes: &HitBoxes) {
        if let Some(l) = self.e.layer
            && let Some((_, b)) = boxes.iter().find(|x| x.0 == l) {
            // тот же вид, что у рамок на ролике: цвет акцента на тёмной подложке
            pnt.rect_stroke(
                b.expand(2.0),
                CornerRadius::same(4),
                Stroke::new(3.5, Color32::from_black_alpha(UNDER)),
                StrokeKind::Outside,
            );
            pnt.rect_stroke(
                b.expand(3.0),
                CornerRadius::same(3),
                Stroke::new(1.5, p.accent),
                StrokeKind::Outside,
            );
            if matches!(l, Layer::Banner(_)) {
                for q in banner_corners(*b) {
                    let over = resp.hover_pos().is_some_and(|hp| hits_corner(q, hp));
                    handle(pnt, q, vec2(10.0, 10.0), p, over);
                }
            }
            }
    }

    fn frame_dividers(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        r: Rect,
        resp: &egui::Response,
        boxes: &HitBoxes,
        playing: bool,
    ) -> DividerHit {
        let (w, h) = (r.width(), r.height());
        let pnt = ui.painter_at(r);
        // За пределами «Рамок» разделитель не должен перекрывать слои и забирать жест.
        let show_dividers = self.e.mode == "split"
            && self.tool == 0
            && self.time_sel.is_none()
            && !self.e.manual_layout()
            && self.foot_drag.is_none();
        let corner_hit = |pp: Pos2| {
            self.e
                .footage_at(w, h, pp.x - r.left(), pp.y - r.top())
                .is_some_and(|(_, b, _)| placement::corner_at(frame_rect(r, b), pp).is_some())
        };
        let skip_divider = resp.hover_pos().is_some_and(corner_hit);
        if !show_dividers {
            self.div_drag = None;
        }
        let edges = if show_dividers {
            self.split_edges(h)
        } else {
            vec![]
        };
        let near = |y: f32| {
            edges
                .iter()
                .enumerate()
                .map(|(j, e)| (j, (y - r.top() - e.0).abs()))
                .filter(|q| q.1 <= 10.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|q| q.0)
        };
        // уголок выбранного баннера на виду, поэтому он важнее границы
        let sel_banner = match self.e.layer {
            Some(Layer::Banner(i)) if !playing => boxes.iter().find(|x| x.0 == Layer::Banner(i)).map(|x| x.1),
            _ => None,
        };
        let on_corner = |pp: Pos2| sel_banner.is_some_and(|b| on_banner_corner(b, pp));
        let (pressed, down, ppos, origin) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.interact_pos(),
                i.pointer.press_origin(),
            )
        });
        let div_was = self.div_drag.is_some();
        if pressed && resp.contains_pointer() && !skip_divider
            && let Some(pp) = ppos.filter(|pp| !on_corner(*pp)) {
            if let Some(j) = near(pp.y) {
                self.div_drag = Some(j);
                self.div_off = pp.y - r.top() - edges[j].0;
                self.out_drag = None;
                self.foot_drag = None;
                self.e.layer = None;
                self.tool = 0;
            }
            }
        if let Some(j) = self.div_drag {
            if !down {
                self.div_drag = None;
                self.scene_drag = None;
            } else if let (Some(pp), Some(&(_, ytop, pair))) = (ppos, edges.get(j)) {
                // простой клик границу не двигает: доли меняются, только когда мышь сдвинулась
                if origin.is_some_and(|o| (o.y - pp.y).abs() >= 1.0) {
                    let sh = self.e.shares();
                    let both = sh[j] + sh[j + 1];
                    let top = (((pp.y - self.div_off - r.top() - ytop) / pair.max(1.0)) as f64 * both)
                        .round()
                        .max(10.0)
                        .min((both - 10.0).max(10.0));
                    self.e.rects[j].weight = top;
                    self.e.rects[j + 1].weight = both - top;
                    for (kk, rr) in self.e.rects.iter_mut().enumerate() {
                        if kk != j && kk != j + 1 {
                            rr.weight = sh[kk];
                        }
                    }
                    self.e.refit();
                }
            }
        }
        let div_hot = self.div_drag.or_else(|| {
            if skip_divider || self.out_drag.is_some() {
                None
            } else {
                resp.hover_pos()
                    .filter(|hp| resp.hovered() && !on_corner(*hp))
                    .and_then(|hp| near(hp.y))
            }
        });
        if show_dividers {
            let ppp = ui.pixels_per_point();
            let sh = self.e.shares();
            // границы считаются заново: линия уже стоит там, куда её только что сдвинули
            for (j, (yb, _, _)) in self.split_edges(h).into_iter().enumerate() {
                let hot = div_hot == Some(j);
                let y = ((r.top() + yb) * ppp).round() / ppp;
                // На паузе не закрываем края маски ручкой. Зона захвата по всей ширине сохранена.
                if !hot {
                    if !playing && resp.hovered() {
                        for x in [r.left() + 4., r.right() - 4.] {
                            let mark = Rect::from_center_size(pos2(x, y), vec2(8., 3.));
                            pnt.rect_filled(mark.expand(1.), 2., Color32::from_black_alpha(UNDER));
                            pnt.rect_filled(mark, 2., Color32::WHITE);
                        }
                    }
                    continue;
                }
                pnt.hline(r.x_range(), y, Stroke::new(3., Color32::from_black_alpha(UNDER)));
                pnt.hline(r.x_range(), y, Stroke::new(1.5, p.accent));
                let grip = Rect::from_center_size(pos2(r.center().x.round(), y), vec2(34.0, 7.0));
                pnt.rect_filled(
                    grip.expand(1.0),
                    CornerRadius::same(5),
                    Color32::from_black_alpha(UNDER + 30),
                );
                pnt.rect_filled(grip, CornerRadius::same(4), p.accent);
                pnt.rect_stroke(
                    grip,
                    CornerRadius::same(4),
                    Stroke::new(1.0, Color32::WHITE),
                    StrokeKind::Inside,
                );
                if self.div_drag == Some(j) {
                    // пока тянут, рядом с ручкой видны доли верхней и нижней рамки
                    let text = format!("{:.0}% / {:.0}%", sh[j], sh[j + 1]);
                    let sz = tag_size(&pnt, &text);
                    let mut at = pos2(grip.right() + 8.0, y - sz.y / 2.0);
                    if at.x + sz.x > r.right() - 2.0 {
                        at = pos2(r.center().x - sz.x / 2.0, y - 10.0 - sz.y);
                    }
                    tag_at(
                        &pnt,
                        pos2(
                            at.x.round(),
                            at.y.clamp(r.top() + 2.0, (r.bottom() - sz.y - 2.0).max(r.top() + 2.0))
                                .round(),
                        ),
                        &text,
                        p.accent,
                        p.on_accent,
                    );
                }
            }
            if div_hot.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
        }
        DividerHit {
            handling: div_was || self.div_drag.is_some(),
            hovered: div_hot.is_some(),
        }
    }

    fn begin_canvas_drag(&mut self, ui: &mut Ui, r: Rect, resp: &egui::Response, boxes: &HitBoxes) {
        let (w, h) = (r.width(), r.height());
        let fx = |pp: Pos2| [((pp.x - r.left()) / w) as f64, ((pp.y - r.top()) / h) as f64];
        let origin = ui.input(|i| i.pointer.press_origin());
        let from = if resp.drag_started() {
            origin.or(resp.interact_pointer_pos())
        } else {
            resp.interact_pointer_pos()
        };
        if let Some(pp) = from {
            self.out_drag = None;
            let mut resize = false;
            if let Some(Layer::Banner(i)) = self.e.layer
                && let Some((_, b)) = boxes.iter().find(|x| x.0 == Layer::Banner(i)) {
                resize = on_banner_corner(*b, pp);
                }
            if !resize {
                let hit = boxes
                    .iter()
                    .rev()
                    .find(|(_, b)| b.expand(6.0).contains(pp))
                    .map(|x| x.0);
                {
                    let mut hit = hit;
                    if hit.is_none() && self.e.has_sdvg() {
                        let (y0, y1) = self.e.sdvg_box(h);
                        if pp.y >= r.top() + y0 && pp.y <= r.top() + y1 {
                            hit = Some(Layer::Sdvg);
                        }
                    }
                    self.e.layer = hit;
                    if hit.is_some() {
                        self.time_sel = None;
                    }
                    self.foot_drag = None;
                    if hit.is_none() {
                        // мимо надписей и баннеров: тянем саму картинку в рамке
                        if let Some((i, dst, src)) = self.e.footage_at(w, h, pp.x - r.left(), pp.y - r.top())
                        {
                            let grab = self.placement_grab(
                                i,
                                frame_rect(r, dst),
                                self.placement_area(r),
                                pp,
                                ui.input(|s| s.modifiers.ctrl),
                            );
                            if resp.double_clicked() && grab.is_some() {
                                self.e.set_placement(i, None);
                            }
                            self.foot_drag = Some((i, src, dst, grab));
                            if self.e.mode == "split" {
                                self.e.active = i;
                                self.time_sel = None;
                                self.tool = 0;
                            }
                        }
                    }
                    match hit {
                        Some(Layer::Text(i)) => self.select_text(i),
                        Some(Layer::Blur(_)) => self.tool = BLUR_TOOL,
                        Some(Layer::Banner(_)) => self.tool = 3,
                        Some(Layer::Subs) => self.tool = 2,
                        Some(Layer::Sdvg) => self.tool = 4,
                        None => {}
                    }
                }
            }
            // Для текста сохраняем точку захвата относительно видимого блока.
            let anchor = match self.e.layer {
                Some(layer @ Layer::Text(_)) => boxes
                    .iter()
                    .find(|(l, _)| *l == layer)
                    .map_or([0.; 2], |(_, b)| fx(b.center())),
                _ => self.e.sdvg_pan,
            };
            self.out_drag = Some((pp, anchor, resize));
        }
    }

    fn update_canvas_drag(&mut self, ui: &mut Ui, p: &Pal, r: Rect, resp: &egui::Response) {
        let (w, h) = (r.width(), r.height());
        let fx = |pp: Pos2| [((pp.x - r.left()) / w) as f64, ((pp.y - r.top()) / h) as f64];
        if (resp.dragged() || (resp.drag_stopped() && self.foot_drag.is_some()))
            && let (Some(pp), Some((start, pan0, resize))) = (resp.interact_pointer_pos(), self.out_drag) {
                let [x, y] = fx(pp);
                if let (Some((i, src, dst, grab)), None) = (self.foot_drag, self.e.layer) {
                    if let Some(grab) = grab {
                        self.place_frame(ui, p, r, i, frame_rect(r, dst), pp - start, grab);
                    } else {
                        self.e.move_footage(i, src, dst, pp.x - start.x, pp.y - start.y);
                    }
                } else {
                    match self.e.layer {
                        Some(Layer::Text(i)) => {
                            let delta = pp - start;
                            self.e.texts[i].x = (pan0[0] + (delta.x / w) as f64).clamp(0., 1.);
                            self.e.texts[i].y = (pan0[1] + (delta.y / h) as f64).clamp(0., 1.);
                        }
                        Some(Layer::Banner(i)) if resize => {
                            let bx = self.e.banners[i].x;
                            self.e.banners[i].w =
                                ((2.0 * (x - bx).abs()) * 100.0).round().clamp(5.0, 100.0) / 100.0;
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
                                self.e.sdvg_pan = [
                                    (pan0[0] - ((pp.x - start.x) / w) as f64).clamp(0.0, 1.0),
                                    (pan0[1] - ((pp.y - start.y) / sh) as f64).clamp(0.0, 1.0),
                                ];
                            }
                        }
                        Some(Layer::Blur(_)) | None => {}
                    }
                }
            }
        // после простого клика перетаскивания нет: иначе граница рамок перестала бы подсвечиваться
        if resp.drag_stopped() || resp.clicked() {
            self.out_drag = None;
            self.foot_drag = None;
        }
    }

    fn hover_canvas(&mut self, ui: &mut Ui, p: &Pal, r: Rect, resp: &egui::Response, boxes: &HitBoxes) {
        let (w, h) = (r.width(), r.height());
        if let Some(hp) = resp.hover_pos() {
            let on_layer = boxes.iter().any(|(_, b)| b.contains(hp));
            let foot = if on_layer {
                None
            } else {
                self.e.footage_at(w, h, hp.x - r.left(), hp.y - r.top())
            };
            if on_layer || foot.is_some() || self.foot_drag.is_some() {
                ui.ctx().set_cursor_icon(if resp.dragged() {
                    egui::CursorIcon::Grabbing
                } else {
                    egui::CursorIcon::Grab
                });
            }
            if !on_layer {
                self.placement_handles(ui, p, r, resp);
            }
            // колесо над картинкой в рамке: ближе или дальше
            let wheel: f32 = ui.input(|i| {
                i.raw
                    .events
                    .iter()
                    .filter_map(|e| {
                        if let egui::Event::MouseWheel {
                            delta,
                            unit: egui::MouseWheelUnit::Line | egui::MouseWheelUnit::Page,
                            ..
                        } = e
                        {
                            Some(delta.y)
                        } else {
                            None
                        }
                    })
                    .sum()
            });
            if let (Some((i, dst, _)), true) = (foot, wheel.abs() > 0.5) {
                if self.tool == 0 && !ui.input(|s| s.modifiers.ctrl) {
                    let d = frame_rect(r, dst);
                    let a = self.placement_area(r);
                    if d.is_positive() && a.is_positive() {
                        let scale = self.e.placement(i).map_or(1., |v| v[2]);
                        let k = if wheel > 0. { 1. / 0.92 } else { 0.92_f32 };
                        let k = k
                            .min(3. * a.width() / d.width())
                            .min(3. * a.height() / d.height())
                            .min(16. / scale)
                            .max(0.05 / scale);
                        let c = hp + (d.center() - hp) * k - a.min;
                        self.e
                            .set_placement(i, Some([c.x / a.width(), c.y / a.height(), scale * k]));
                    }
                } else if self
                    .e
                    .zoom_footage(i, if wheel > 0.0 { 0.92 } else { 1.0 / 0.92 })
                    && self.e.mode == "split"
                {
                    self.e.active = i;
                }
                self.hist_hold = ui.input(|i| i.time) + 0.4;
            }
        }
    }

    fn split_edges(&self, h: f32) -> Vec<(f32, f32, f32)> {
        let (mut top, mut mh) = (0.0, h);
        if self.e.has_sdvg() {
            let (y0, y1) = self.e.sdvg_box(h);
            mh = h - (y1 - y0);
            top = if self.e.sdvg_top { y1 } else { 0.0 };
        }
        let hs = self.e.panel_slots();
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
}
