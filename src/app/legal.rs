//! Offline notices for both the standalone executable and ZIP builds.
use super::*;

fn state() -> Id { Id::unique("about-licenses") }

pub(super) fn button(ui: &mut Ui, p: &Pal) {
    if w::button(ui, p, "Лицензии", Kind::Soft).clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(state(),0_usize));
    }
}

pub(super) fn show(ui: &mut Ui, p: &Pal) {
    let Some(mut page) = ui.ctx().data(|d| d.get_temp::<usize>(state())) else { return };
    let extent = ui.ctx().content_rect().size();
    let modal = egui::Modal::new(state().with("window")).backdrop_color(w::backdrop(p))
        .frame(w::card(p).inner_margin(16))
        .show(ui.ctx(),|ui| {
            let width=(extent.x-64.).clamp(240.,850.);
            ui.set_width(width);
            let close = ui.horizontal_wrapped(|ui|{
                w::seg(ui,p,"notice-tabs",&["FastClipper","Компоненты"],&mut page);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    w::button(ui,p,"Закрыть",Kind::Soft).clicked()
                }).inner
            }).inner;
            static APP: std::sync::LazyLock<Vec<&str>> =
                std::sync::LazyLock::new(||include_str!("../../LICENSE").lines().collect());
            static PARTS: std::sync::LazyLock<Vec<&str>> =
                std::sync::LazyLock::new(||include_str!("../../THIRD-PARTY-NOTICES.txt").lines().collect());
            let lines = if page == 0 { &*APP } else { &*PARTS };
            ui.add_space(8.);
            // Only lay out the lines actually on screen. No file writes or browser.
            let height=(extent.y-158.).clamp(84.,560.);
            egui::ScrollArea::both().id_salt(("legal",page)).auto_shrink([false,false])
                .min_scrolled_height(height).max_height(height)
                .show_rows(ui,18.,lines.len(),|ui,range| {
                    for &line in &lines[range] {
                        ui.add_sized([0.,18.],egui::Label::new(egui::RichText::new(line)
                            .font(w::f(w::T_TEXT)).color(p.text)).extend().selectable(true));
                    }
                });
            close
        });
    let closed=modal.inner || modal.should_close();
    ui.ctx().data_mut(|d|{
        if closed {d.remove::<usize>(state());} else {d.insert_temp(state(),page);}
    });
}
