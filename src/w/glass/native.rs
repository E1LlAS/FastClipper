//! Adapter for egui's buttons, popups and ComboBox triggers. Replace only
//! the paint slot belonging to that control. Never scan or recolour unrelated
//! shapes, use framebuffer pixels, or recreate native interaction IDs.
use super::*;

fn key() -> Id { Id::unique("fc_native_glass_skin") }

pub(in crate::w) fn configure(ctx: &egui::Context, p: &Pal) {
    ctx.data_mut(|d| {
        if active(p) { d.insert_temp(key(), *p); }
        else { d.remove::<Pal>(key()); }
    });
}

struct Native {
    p: Pal,
    slot: egui::layers::ShapeIdx,
}

impl Native {
    fn reserve(ui: &Ui) -> Option<Self> {
        let p = ui.ctx().data(|d| d.get_temp::<Pal>(key()))?;
        Some(Self { p, slot: ui.painter().add(Shape::Noop) })
    }

    fn finish(self, ui: &Ui, resp: &Response, selected: bool) {
        let r = resp.rect;
        if !ui.is_rect_visible(r) || r.width().min(r.height()) < 12. { return; }
        // In egui 0.37 the frame, if present, precedes the atoms. The
        // swatch/label/chevron each have their own smaller content rect.
        let id = ui.layer_id();
        ui.ctx().graphics_mut(|graphics| {
            let Some(list) = graphics.get_mut(id) else { return; };
            let first = egui::layers::ShapeIdx(self.slot.0 + 1);
            list.mutate_shape(first, |entry| {
                if let Shape::Rect(frame) = &entry.shape
                    && frame.brush.is_none() && frame.rect.center().distance(r.center()) < 1.
                    && (frame.rect.size() - r.size()).length() <= 6. {
                    entry.shape = Shape::Noop;
                }
            });
        });
        let p = &self.p;
        let mut lens = Lens::soft(r, p, r.height()*0.5);
        let hover = ui_icons::Skin::load(ui.ctx()).hover(ui, resp.hovered());
        let h = ui.ctx().animate_bool_with_time(resp.id.with("native_lens"), hover, 0.12);
        lens.fill = lerp(if selected { p.sel } else { p.soft }, p.soft_hover, h * 0.63);
        lens.tint = if !resp.enabled(){0.16} else if selected { 0.78 } else { 0.44 + 0.14*h };
        let light = Light::for_response(ui, resp);
        ui.painter().set(self.slot, face_shapes(ui.painter(), p, lens, light));
        if resp.has_focus() && !resp.hovered() {
            ui.painter().rect_stroke(r.shrink(1.7), 14, Stroke::new(1.5, p.text), StrokeKind::Inside);
        }
    }
}

pub(crate) trait GlassCombo {
    fn show_combo<R>(self, ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>>;
}

impl GlassCombo for egui::ComboBox<'_> {
    fn show_combo<R>(self, ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
        let slot = Native::reserve(ui);
        let out = self.show_ui(ui, contents);
        if let Some(slot) = slot { slot.finish(ui, &out.response, out.inner.is_some()); }
        out
    }
}

pub(crate) trait GlassUi {
    fn fc_button<'a>(&mut self, text: impl egui::IntoAtoms<'a>) -> Response;
    fn fc_menu<'a, R>(&mut self, text: impl egui::IntoAtoms<'a>, contents: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>>;
    fn fc_add(&mut self, enabled: bool, button: egui::Button<'_>, selected: bool) -> Response;
    fn fc_choice<'a>(&mut self, selected: bool, text: impl egui::IntoAtoms<'a>) -> Response;
    fn fc_value<'a, T: PartialEq>(&mut self, current: &mut T, value: T, text: impl egui::IntoAtoms<'a>) -> Response;
}

impl GlassUi for Ui {
    fn fc_button<'a>(&mut self, text: impl egui::IntoAtoms<'a>) -> Response {
        let slot = Native::reserve(self);
        let out = self.button(text);
        if let Some(slot) = slot { slot.finish(self, &out, false); }
        out
    }

    fn fc_menu<'a, R>(&mut self, text: impl egui::IntoAtoms<'a>, contents: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<Option<R>> {
        let slot = Native::reserve(self);
        let out = self.menu_button(text, contents);
        if let Some(slot) = slot { slot.finish(self, &out.response, out.inner.is_some()); }
        out
    }

    fn fc_add(&mut self, enabled: bool, button: egui::Button<'_>, selected: bool) -> Response {
        let slot = Native::reserve(self);
        let out = self.add_enabled(enabled, button);
        if let Some(slot) = slot { slot.finish(self, &out, selected); }
        out
    }

    fn fc_choice<'a>(&mut self, selected: bool, text: impl egui::IntoAtoms<'a>) -> Response {
        let slot = Native::reserve(self);
        let out = self.selectable_label(selected, text);
        if let Some(slot) = slot { slot.finish(self, &out, selected); }
        out
    }

    fn fc_value<'a, T: PartialEq>(&mut self, current: &mut T, value: T, text: impl egui::IntoAtoms<'a>) -> Response {
        let selected = *current == value;
        let slot = Native::reserve(self);
        let out = self.selectable_value(current, value, text);
        if let Some(slot) = slot { slot.finish(self, &out, selected); }
        out
    }
}

/// A numeric control owns its rail, thumb, and optional value button.
/// Bound the adapter to exactly the paint slots created by this widget.
/// Text, caret, keyboard handling and pointer capture stay with egui.
pub(crate) fn number(ui:&mut Ui, widget:impl egui::Widget)->Response {
    let Some(native)=Native::reserve(ui) else {return ui.add(widget)};
    let resp=ui.add(widget);
    if !ui.is_rect_visible(resp.rect){return resp;}
    let id=ui.layer_id();
    let parts=ui.ctx().graphics_mut(|g|{
        let Some(list)=g.get_mut(id) else {return Vec::new()};
        let mut fragments=Vec::new();
        for i in native.slot.0+1..list.next_idx().0 {
            let at=egui::layers::ShapeIdx(i);
            list.mutate_shape(at,|entry|{
                if let Shape::Rect(frame)=&entry.shape
                    && frame.brush.is_none() && frame.fill!=Color32::TRANSPARENT
                    && frame.rect.width()>=12. && resp.rect.expand(3.).contains_rect(frame.rect)
                {
                    fragments.push((at,frame.rect));
                }
            });
        }
        fragments
    });
    let p=&native.p;
    let thumb=parts.iter().find(|(_,r)|r.height()>=12. && r.width()<r.height()*0.91).map(|(_,r)|*r);
    let mut light=Light::for_response(ui,&resp);
    light.wave=None;
    for (idx,r) in parts {
        if r.height()<12. {
            if let Some(knob)=thumb {
                let rail=Rect::from_center_size(r.center(),vec2(r.width(),4.));
                let mut fill=rail;
                fill.max.x=knob.center().x.clamp(rail.left(),rail.right());
                let background=Shape::rect_filled(rail,2,p.text.gamma_multiply(0.16));
                let progress=Shape::rect_filled(fill,2,p.text.gamma_multiply(0.50));
                ui.painter().set(idx,Shape::Vec(vec![background,progress]));
            }
            continue;
        }
        if Some(r)==thumb {
            let size=r.width().min(r.height()).clamp(12.,20.);
            let knob=Rect::from_center_size(r.center(),Vec2::splat(size));
            let lens=Lens{rect:knob,radius:size*0.5,tint:0.94,fill:p.text,ink:p.card};
            ui.painter().set(idx,face_shapes(ui.painter(),p,lens,light));
            if resp.has_focus() && !resp.hovered() {
                ui.painter().circle_stroke(knob.center(),size*0.5+2.,Stroke::new(1.3,p.text));
            }
        } else if r.height()>=24. && r.width()>=24. {
            let lens=Lens::soft(r,p,r.height().min(24.)*0.5);
            ui.painter().set(idx,face_shapes(ui.painter(),p,lens,light));
            if resp.has_focus() && !resp.hovered() {
                ui.painter().rect_stroke(r,12,Stroke::new(1.3,p.text),StrokeKind::Inside);
            }
        }
    }
    resp
}
