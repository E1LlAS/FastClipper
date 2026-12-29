//! Формы рамок в настройках и предпросмотре редактора.
use crate::{edit::FrameShape, w::{self, Pal}};
use egui::{Color32, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, TextureId, Ui, pos2, vec2};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// Отдельный фон для каждой рамки. Сначала берём выбранную область кадра,
/// иначе в размытие маленькой камеры попадают пиксели игры из-за её границ.
#[derive(Default)]
pub struct Backdrop {
    tex: Option<egui::TextureHandle>,
    region: Option<([f32;4], f32)>,
}

pub(crate) fn backdrop_rgb(frame: &(usize,usize,Vec<u8>), uv: [f32;4], aspect: f32) -> image::RgbImage {
    let (w,h,rgb) = frame;
    let x = (uv[0] * *w as f32).floor().clamp(0., (*w-1) as f32) as usize;
    let y = (uv[1] * *h as f32).floor().clamp(0., (*h-1) as f32) as usize;
    let end_x = ((uv[2] * *w as f32) as usize).clamp(x+1,*w);
    let end_y = ((uv[3] * *h as f32) as usize).clamp(y+1,*h);
    let (cw,ch) = ((end_x-x) as f32,(end_y-y) as f32);
    let (bw,bh) = if aspect >= 1.0 {
        (96,(96. / aspect).round().max(4.) as u32)
    } else {
        ((96. * aspect).round().max(4.) as u32,96)
    };
    let (dx,dy) = (cw.min(ch*aspect),ch.min(cw/aspect));
    let small = image::RgbImage::from_fn(bw,bh,|i,j| {
        let u = (i as f32 + 0.5) / bw as f32 - 0.5;
        let v = (j as f32 + 0.5) / bh as f32 - 0.5;
        let sx = (x + (cw*0.5 + u*dx) as usize).min(end_x-1);
        let sy = (y + (ch*0.5 + v*dy) as usize).min(end_y-1);
        let off = (sy * *w + sx) * 3;
        image::Rgb([rgb[off],rgb[off+1],rgb[off+2]])
    });
    let mut image = image::imageops::blur(&small, 1.9);
    for channel in image.as_mut() { *channel = channel.saturating_sub(20); }
    image
}

impl Backdrop {
    pub fn invalidate(&mut self) { self.region = None; }

    pub fn paint(&mut self, pnt:&Painter, frame:&(usize,usize,Vec<u8>), dst:Rect, uv:[f32;4], mirror:bool) {
        if !dst.is_positive() || frame.0 == 0 || frame.1 == 0 || frame.2.len() < frame.0 * frame.1 * 3 { return; }
        let aspect = dst.width() / dst.height();
        if self.region != Some((uv,aspect)) {
            let img = backdrop_rgb(frame,uv,aspect);
            let ci = egui::ColorImage::from_rgb([img.width() as usize,img.height() as usize],img.as_raw());
            match &mut self.tex {
                Some(t) => t.set(ci,egui::TextureOptions::LINEAR),
                None => self.tex = Some(pnt.ctx().load_texture("frame_blur",ci,egui::TextureOptions::LINEAR)),
            }
            self.region = Some((uv,aspect));
        }
        if let Some(t) = &self.tex {
            let (a,b) = if mirror { (1.,0.) } else { (0.,1.) };
            pnt.image(t.id(),dst,Rect::from_min_max(pos2(a,0.),pos2(b,1.)),Color32::WHITE);
        }
    }
}

#[test]
fn backdrop_only_samples_the_selected_frame() {
    let rgb = image::RgbImage::from_fn(160,90,|x,_| if x < 80 {
        image::Rgb([255,0,0])
    } else { image::Rgb([0,255,0]) });
    let frame = (160,90,rgb.into_raw());
    for aspect in [0.25, 1.0, 3.2] {
        let small = backdrop_rgb(&frame,[0.5,0.,1.,1.],aspect);
        assert!(small.pixels().all(|p| p[0]==0 && p[1]>220 && p[2]==0));
    }
}

const CHOICES: [(FrameShape, &str); 4] = [
    (FrameShape::Rect, "Обычная"),
    (FrameShape::Rounded, "Скругление"),
    (FrameShape::Circle, "Круг"),
    (FrameShape::Oval, "Овал"),
];

/// В коротком окне под формами есть ещё настройки доли и обрезки.
pub fn scroll_hint(ui:&mut Ui) {
    let style=&mut ui.spacing_mut().scroll;
    style.floating=true;
    style.floating_width=4.;
    style.bar_width=8.;
    style.dormant_handle_opacity=0.46;
    style.dormant_background_opacity=0.10;
    style.foreground_color=true;
}

fn option(shape:FrameShape, current:FrameShape, aspect:f32)->FrameShape {
    match shape {
        FrameShape::Rounded => if current.rounded_pct().is_some() {current} else {shape},
        FrameShape::Oval => match current {
            FrameShape::Oval | FrameShape::Portrait => current,
            _ if (0.86..=1.16).contains(&aspect) => FrameShape::Portrait,
            _ => shape,
        },
        _ => shape,
    }
}

fn cell_layout(width:f32) -> (usize, f32, f32) {
    let count=if width>=300. {4} else {2};
    let cell=((width-6.*(count-1) as f32)/count as f32).max(1.);
    (count,cell,if count==4 {65.} else {46.})
}

pub(crate) fn section(ui:&mut Ui,p:&Pal,title:&str,current:&str,open:bool)->egui::Response {
    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), w::CTL_H), Sense::click());
    let hot = response.hovered() || response.has_focus();
    let color = if hot { p.text } else { p.muted };
    let painter = ui.painter_at(row);
    if hot { painter.rect_filled(row, 6., p.soft_hover); }
    let icon_surface = if hot { p.soft_hover } else { p.card };
    let tint = if response.enabled() {
        w::accent_glyph_between(p, color, p.card, p.soft_hover, icon_surface, false)
    } else { color };
    w::icon_hover_for(ui, row.left_center() + vec2(10.,0.), if open { '\u{e136}' } else { '\u{e13a}' },
        14., tint, response.id, response.enabled() && response.hovered());
    let label = w::icon_label(&painter,row.left_center()+vec2(23.,0.), egui::Align2::LEFT_CENTER, title, w::f(w::T_TEXT), color);
    let value = painter.layout_no_wrap(current.into(), w::f(w::T_HINT), p.muted);
    if row.right() - label.right() >= value.size().x + 14. {
        let top = w::label_top(&painter, &value, row.center().y);
        painter.galley(egui::pos2(row.right()-value.size().x-6.,top),value,p.muted);
    }
    response.widget_info(||egui::WidgetInfo::labeled(egui::Role::Button,ui.is_enabled(),
        if current.is_empty() {title.to_owned()} else {format!("{title} · {current}")}));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Используем уже загруженную текстуру видео и координаты выбранной рамки.
/// Никаких дополнительных декодеров и кадровых буферов у миниатюр нет.
pub fn picker(ui:&mut Ui,p:&Pal,shape:&mut FrameShape,title:&str,
    panel:&mut Option<String>,tex:Option<TextureId>,region:crate::edit::Rect4,size:(u32,u32))->bool {
    let open = panel.as_deref() == Some(title);
    let current = match *shape {
        FrameShape::Rect => crate::t("Обычная"),
        FrameShape::Circle => crate::t("Круг"),
        FrameShape::Oval => crate::t("Овал"),
        FrameShape::Portrait => crate::t("Овал 4:5"),
        _ => crate::t("Скругление"),
    };
    if section(ui,p,title,current,open)
        .on_hover_text(if open { crate::t("Свернуть выбор формы") } else { crate::t("Выбрать форму") }).clicked() {
        *panel = (!open).then(|| title.to_owned());
    }
    if panel.as_deref() != Some(title) { return false; }
    let before=*shape;
    let [l,t,r,b]=region.map(|v|v.clamp(0.,1.) as f32);
    let uv=Rect::from_min_max(pos2(l,t),pos2(r,b));
    let aspect=((r-l).max(0.001)*size.0.max(1) as f32/((b-t).max(0.001)*size.1.max(1) as f32)).clamp(0.05,20.);
    let width=ui.available_width();
    let (cols,cw,ch)=cell_layout(width);
    let (area,group)=ui.allocate_exact_size(vec2(width,if cols==4 {ch} else {2.*ch+6.}),Sense::hover());
    let cells:[_;4]=std::array::from_fn(|i|{
        let (kind,label)=CHOICES[i];
        let value=option(kind,before,aspect);
        let at=area.min+vec2((i%cols) as f32*(cw+6.),(i/cols) as f32*(ch+6.));
        let rect=Rect::from_min_size(at,vec2(cw,ch));
        let response=ui.interact(rect,group.id.with(i),Sense::click());
        if response.clicked(){*shape=value;}
        (value,crate::t(label),response)
    });
    let painter=ui.painter();
    for (value,label,response) in cells {
        let rect=response.rect;
        let selected=*shape==value;
        let hot=response.hovered() || response.has_focus();
        let base=if hot {p.soft_hover}else{p.soft};
        painter.rect_filled(rect,8.,base);
        if selected || hot {
            if selected {painter.rect_filled(rect,8.,p.accent.gamma_multiply(0.16));}
            painter.rect_stroke(rect,8.,Stroke::new(if selected {2.}else{1.},p.accent),StrokeKind::Inside);
        }
        let center=if cols==4 {rect.center_top()+vec2(0.,23.)} else {rect.left_center()+vec2(26.,0.)};
        let (mw,mh):(f32,f32)=if cols==4 {((cw-14.).min(60.),34.)} else {(38.,28.)};
        let side=mh.min(mw/aspect);
        let dst=Rect::from_center_size(center,vec2(side*aspect,side));
        if let Some(id)=tex.filter(|_|uv.is_positive()) {
            paint(painter,id,dst,uv,value);
            edge(painter,dst,value,Color32::from_white_alpha(102),0.9);
        } else {
            // До первого кадра рисуем цельную фигуру, чтобы были видны углы.
            let dst=bounds(Rect::from_center_size(center,vec2(mw.min(mh*1.5),mh)),value);
            let fill=if selected {p.accent} else {p.muted};
            if value==FrameShape::Rect {painter.rect_filled(dst,0.,fill);}
            else {painter.add(Shape::convex_polygon(contour(dst,value,0.,12),fill,Stroke::NONE));}
        }
        let (pos,max_w)=if cols==4 {(rect.center_bottom()-vec2(0.,14.),cw-5.)}
            else {(pos2(rect.center().x+22.,rect.center().y),cw-52.)};
        let mut font=w::f(12.);
        let tw=painter.layout_no_wrap(label.to_string(),font.clone(),p.text).size().x;
        font.size=(font.size*(max_w/tw.max(1.)).min(1.)).max(10.);
        painter.text(pos,egui::Align2::CENTER_CENTER,label,font,p.text);
        response.widget_info(||egui::WidgetInfo::selected(egui::Role::RadioButton,ui.is_enabled(),selected,label));
        response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(match value {
            FrameShape::Circle=>crate::t("Круг из центра рамки. Лицо сохраняет пропорции."),
            FrameShape::Portrait=>crate::t("Вертикальный овал 4:5 по центру рамки"),
            FrameShape::Oval=>crate::t("Овал по размеру рамки"),
            FrameShape::Rect=>crate::t("Вся область без обрезки углов"),
            _=>crate::t("Радиус углов можно изменить под миниатюрами"),
        });
    }
    if let Some(pct)=shape.rounded_pct() {
        ui.horizontal(|ui|{
            w::label(ui,p,crate::t("Радиус углов"),w::T_TEXT,true);
            ui.spacing_mut().slider_width=(ui.available_width()-50.).max(60.);
            let mut radius=pct;
            if crate::w::number(ui,egui::Slider::new(&mut radius,1..=50).show_value(false)).changed() {
                *shape=if radius==18 {FrameShape::Rounded} else {FrameShape::RoundedAt(radius)};
            }
            w::label(ui,p,format!("{radius} %"),w::T_TEXT,false);
        });
    } else if matches!(*shape,FrameShape::Oval|FrameShape::Portrait) {
        let mut portrait=*shape==FrameShape::Portrait;
        if w::check(ui,p,&mut portrait,"Портретный овал 4:5").on_hover_text(crate::t("Обрезать по центру без растяжения. Выключи, чтобы овал повторял пропорции рамки.")).changed() {
            *shape=if portrait {FrameShape::Portrait} else {FrameShape::Oval};
        }
    }
    before!=*shape
}

pub(crate) fn bounds(dst: Rect, shape: FrameShape) -> Rect {
    if let Some(a) = shape.mask_aspect() {
        let h=dst.height().min(dst.width()/a);
        Rect::from_center_size(dst.center(),vec2(h*a,h))
    } else {
        dst
    }
}

/// Обрезаем более длинную ось в пикселях исходника. Пропорции UV сами по себе
/// не указывают, квадратная ли это область у широкоформатной текстуры.
pub(crate) fn crop_uv(uv: Rect, texture_aspect: f32, target_aspect:f32) -> Rect {
    let ratio = texture_aspect * uv.width().abs() / (uv.height().abs()*target_aspect);
    if !ratio.is_finite() || ratio <= 0.0 {
        return uv;
    }
    if ratio > 1.0 {
        let trim = uv.width() * (1.0 - 1.0 / ratio) * 0.5;
        Rect::from_min_max(pos2(uv.min.x + trim, uv.min.y), pos2(uv.max.x - trim, uv.max.y))
    } else {
        let trim = uv.height() * (1.0 - ratio) * 0.5;
        Rect::from_min_max(pos2(uv.min.x, uv.min.y + trim), pos2(uv.max.x, uv.max.y - trim))
    }
}

fn rounded_segments(dst: Rect, shape: FrameShape, pixels_per_point: f32) -> usize {
    let radius = if let Some(pct)=shape.rounded_pct() {
        dst.width().min(dst.height()) * f32::from(pct)/100.
    } else {
        dst.width().max(dst.height()) * 0.5
    };
    ((radius * pixels_per_point).sqrt() * 1.65).ceil().clamp(7.0, 50.0) as usize
}

fn contour(dst: Rect, shape: FrameShape, inset: f32, segments: usize) -> Vec<Pos2> {
    let r = dst.shrink(inset);
    if let Some(pct)=shape.rounded_pct() {
        let radius = (dst.width().min(dst.height()) * f32::from(pct)/100. - inset).max(0.0);
        let mut points = Vec::with_capacity(4 * (segments + 1));
        let corners = [
            (pos2(r.right() - radius, r.top() + radius), -FRAC_PI_2),
            (pos2(r.right() - radius, r.bottom() - radius), 0.0),
            (pos2(r.left() + radius, r.bottom() - radius), FRAC_PI_2),
            (pos2(r.left() + radius, r.top() + radius), PI),
        ];
        for (center, start) in corners {
            for index in 0..=segments {
                let angle = start + FRAC_PI_2 * index as f32 / segments as f32;
                let (y, x) = angle.sin_cos();
                points.push(center + vec2(x, y) * radius);
            }
        }
        points
    } else {
        let count = segments * 4;
        let center = r.center();
        let radii = r.size() * 0.5;
        (0..count).map(|index| {
            let (y, x) = (TAU * index as f32 / count as f32).sin_cos();
            center + vec2(x * radii.x, y * radii.y)
        }).collect()
    }
}

pub fn paint(pnt: &Painter, tex: TextureId, dst: Rect, uv: Rect, shape: FrameShape) {
    if dst.width() <= 0.0 || dst.height() <= 0.0 {
        return;
    }
    if shape == FrameShape::Rect {
        pnt.image(tex, dst, uv, Color32::WHITE);
        return;
    }
    let uv = if let Some(mask_aspect)=shape.mask_aspect() {
        let textures = pnt.ctx().tex_manager();
        let aspect = textures.read().meta(tex).map(|meta| meta.size[0] as f32 / meta.size[1].max(1) as f32)
            .unwrap_or_else(|| dst.width() / dst.height() * uv.height().abs() / uv.width().abs());
        crop_uv(uv, aspect,mask_aspect)
    } else {
        uv
    };
    let dst = bounds(dst, shape);
    let pixels_per_point = pnt.ctx().pixels_per_point();
    let segments = rounded_segments(dst, shape, pixels_per_point);
    let feather = (1.0 / pixels_per_point).min(dst.width().min(dst.height()) * 0.25);
    let outer = contour(dst, shape, 0.0, segments);
    let inner = contour(dst, shape, feather, segments);

    let mut mesh = egui::epaint::Mesh::with_texture(tex);
    let mut vertex = |pos: Pos2, color| {
        let x = (pos.x - dst.left()) / dst.width();
        let y = (pos.y - dst.top()) / dst.height();
        let uv = pos2(uv.left() + x * uv.width(), uv.top() + y * uv.height());
        mesh.vertices.push(egui::epaint::Vertex { pos, uv, color });
    };
    vertex(dst.center(), Color32::WHITE);
    for (&inside, &outside) in inner.iter().zip(&outer) {
        vertex(inside, Color32::WHITE);
        vertex(outside, Color32::TRANSPARENT);
    }
    // Внешнее кольцо плавно гасит альфу на одном физическом пикселе границы.
    for index in 0..inner.len() as u32 {
        let a = 1 + 2 * index;
        let b = 1 + 2 * ((index + 1) % inner.len() as u32);
        mesh.add_triangle(0, a, b);
        mesh.add_triangle(a, a + 1, b);
        mesh.add_triangle(b, a + 1, b + 1);
    }
    pnt.add(Shape::mesh(mesh));
}

pub fn outline(pnt: &Painter, dst: Rect, shape: FrameShape, color: Color32) {
    edge(pnt,dst,shape, Color32::from_black_alpha(145),3.25);
    edge(pnt,dst,shape,color,1.8);
}

fn edge(pnt: &Painter, dst: Rect, shape: FrameShape, color: Color32,width:f32) {
    if dst.width() <= 0.0 || dst.height() <= 0.0 {
        return;
    }
    let stroke = Stroke::new(width, color);
    if shape == FrameShape::Rect {
        pnt.rect_stroke(dst, 0.0, stroke, StrokeKind::Inside);
    } else {
        let dst = bounds(dst, shape);
        let segments = rounded_segments(dst, shape, pnt.ctx().pixels_per_point());
        pnt.add(Shape::closed_line(contour(dst, shape, 0.0, segments), stroke));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circle_keeps_the_center_and_crops_to_square_pixels() {
        let dst = Rect::from_min_size(pos2(20.0, 40.0), vec2(340.0, 190.0));
        let fit = bounds(dst, FrameShape::Circle);
        assert_eq!(fit.size(), egui::Vec2::splat(190.0));
        assert_eq!(fit.center(), dst.center());
        let uv = Rect::from_min_max(pos2(0.21, 0.15), pos2(0.81, 0.85));
        for ratio in [16.0 / 9.0, 9.0 / 16.0] {
            let square = crop_uv(uv,ratio,1.);
            assert!(uv.contains_rect(square));
            assert!(square.center().distance(uv.center()) < 1e-5);
            assert!((square.width() * ratio - square.height()).abs() < 1e-5);
            let portrait=crop_uv(uv,ratio,0.8);
            assert!(uv.contains_rect(portrait));
            assert!(portrait.center().distance(uv.center())<1e-5);
            assert!((portrait.width()*ratio/portrait.height()-0.8).abs()<1e-5);
        }
    }

    #[test]
    fn picker_pointer_selects_each_shape_in_both_layouts() {
        use FrameShape::*;
        for width in [326.,270.] {
            let ctx=egui::Context::default();
            w::setup_fonts(&ctx);
            let p=w::palette("dark");
            let (cols,cw,ch)=cell_layout(width);
            let mut selected=Rect;
            let mut panel=None;
            let mut pos=egui::Pos2::ZERO;
            let mut render=|slot:usize,pressed:Option<bool>| {
                let mut input=egui::RawInput{
                    screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,vec2(width,210.))),
                    ..Default::default()
                };
                if let Some(pressed)=pressed {
                    input.events.push(egui::Event::PointerMoved(pos));
                    input.events.push(egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:Default::default()});
                }
                let mut frame=ctx.run_ui(input,|ui|{
                    let start=ui.next_widget_position();
                    picker(ui,&p,&mut selected,"Форма камеры",&mut panel,None,[0.,0.,1.,1.],(1920,1080));
                    pos=if slot==4 { start+vec2(width/2.,w::CTL_H/2.) } else {
                        start+vec2(cw*0.5+(cw+6.)*(slot%cols) as f32,w::CTL_H+ui.spacing().item_spacing.y+ch*0.5+(ch+6.)*(slot/cols) as f32)
                    };
                });
                frame.textures_delta.clear();
                selected
            };
            // До раскрытия и после сворачивания скрытые миниатюры не реагируют.
            for (slot,expected) in [(2,Rect),(4,Rect),(2,Circle),(3,Oval),(1,Rounded),(0,Rect),
                                    (2,Circle),(4,Circle),(1,Circle),(4,Circle),(1,Rounded)] {
                render(slot,None);
                render(slot,Some(true));
                assert_eq!(render(slot,Some(false)),expected,"width={width}, slot={slot}");
            }
        }
    }

    #[test]
    fn picker_adapts_without_overflow_and_keeps_old_geometry() {
        for width in [238.,280.,300.,326.,350.,510.] {
            let (cols,cw,_)=cell_layout(width);
            assert!(cw*cols as f32+(cols-1) as f32*6.<=width+0.01);
        }
        use FrameShape::*;
        assert_eq!(option(Oval,Rect,1.),Portrait);
        assert_eq!(option(Oval,Oval,1.),Oval);
        assert_eq!(option(Oval,Rect,1.6),Oval);
        assert_eq!(option(Rounded,RoundedAt(31),1.),RoundedAt(31));
        assert_eq!(Rounded.rounded_pct(),Some(18));
        assert_eq!(RoundedAt(255).rounded_pct(),Some(50));
    }
}
