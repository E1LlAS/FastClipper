use super::*;

pub(super) const RAIL_WIDTH: f32 = 172.0;
const ROUTES: [usize; 7] = [0, 2, DESKTOP_TAB, VIDEO_TAB, 1, HISTORY_TAB, SETTINGS_TAB];
const LAYOUT_NAMES: [&str; 2] = ["Классический", "Шкала"];
const LAYOUT_KEYS: [&str; 2] = ["classic", "timeline"];

/// A tall enough viewport can keep the alternate layout's rail for all
/// routes. Changing pages must not switch between a rail and a selector.
pub(super) fn wide_rail(viewport_width: f32, viewport_height: f32) -> bool {
    viewport_height >= 475.0 && viewport_width >= 1120.0
}

pub(super) fn normalize(key: &str) -> &'static str {
    store::normalize_ui_layout(key)
}

pub(super) fn show_rail(layout: &str, viewport:Vec2) -> bool {
    normalize(layout) == "timeline" && wide_rail(viewport.x,viewport.y)
}

pub(super) fn settings(ui: &mut Ui, p: &Pal, selected: &mut String) {
    ui.horizontal_wrapped(|ui| {
        w::form_label(ui,p,"Компоновка",140.,false);
        let mut i = usize::from(normalize(selected) == "timeline");
        if w::theme_picker(ui,p,"app_layout", &LAYOUT_NAMES,&mut i) {
            *selected=LAYOUT_KEYS[i].into();
        }
        w::label(ui,p,"Не меняет тему и не сбрасывает правки.",w::T_HINT,true);
    });
}

impl App {
    pub(super) fn workspace_rail(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        egui::Panel::left("workspace_route_rail").exact_size(RAIL_WIDTH)
            .resizable(false).show_separator_line(false)
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::same(9)))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                if p.glass { w::paint_glass_backdrop(ui.painter(),rect,p); }
                w::paint_control_surface(ui.painter(),rect,p,13);
                ui.add_space(11.0);
                ui.indent("workspace_route_inset", |ui| {
                    w::title(ui,p,"FastClipper",w::T_TITLE);
                    ui.add_space(8.);
                    let width = ui.available_width() - 9.;
                    for &tab in &ROUTES {
                        let active = self.tab==tab;
                        let resp=w::fixed_route_icons(ui,|ui|
                            w::button_exact(ui,p,TABS[tab],if active {Kind::Accent} else {Kind::Soft},width));
                        if resp.clicked() && !active { self.go_tab(tab,now); }
                    }
                    if self.update.is_some() {
                        ui.add_space(9.);
                        self.update_action(ui,p,width);
                    }
                });
            });
    }

}

#[test]
fn glass_and_classic_choices_do_not_constrain_workspace_routes() {
    assert_eq!(ROUTES.len(),TABS.len());
    let mut sorted=ROUTES;
    sorted.sort_unstable();
    assert_eq!(sorted,[0,1,2,3,4,5,6]);
    assert!(wide_rail(1250.,780.) && wide_rail(1450.,780.));
    assert!(!wide_rail(1119.,780.) && !wide_rail(1450.,455.));
    let view=vec2(1800.,950.);
    assert!(!show_rail("workspace",view));
    assert!(!show_rail("unknown",view));
    assert!(show_rail("timeline",view));
    assert!(!show_rail("classic",view));
    assert_eq!(normalize("unknown"),"classic");
    assert_eq!(normalize("workspace"),"classic");
    assert_eq!(normalize("timeline"),"timeline");
}

#[test]
fn appearance_layout_picker_renders_two_names_and_switches_from_legacy_to_timeline() {
    let ctx=egui::Context::default();
    w::setup_fonts(&ctx);
    let p=w::palette("dark");
    w::apply_style(&ctx,&p);
    let screen=Rect::from_min_size(egui::Pos2::ZERO,vec2(620.,180.));
    let mut selected="workspace".to_owned();
    let mut first=ctx.run_ui(egui::RawInput { screen_rect:Some(screen),focused:true,..Default::default() }, |ui| {
        settings(ui,&p,&mut selected);
    });
    let labels:Vec<_>=first.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Text(t)=>Some((t.galley.text().to_owned(),s.shape.visual_bounding_rect().center())),
        _=>None,
    }).collect();
    first.textures_delta.clear();
    assert!(labels.iter().any(|(s,_)| s=="Классический"));
    assert!(!labels.iter().any(|(s,_)| s.contains("Полотно") || s.contains(" · ")));
    let pos=labels.iter().find(|(s,_)|s=="Шкала").expect("timeline shown").1;
    for (time,events) in [
        (0.02,vec![egui::Event::PointerMoved(pos)]),
        (0.04,vec![egui::Event::PointerButton { pos,button:egui::PointerButton::Primary,pressed:true,modifiers:egui::Modifiers::NONE }]),
        (0.06,vec![egui::Event::PointerButton { pos,button:egui::PointerButton::Primary,pressed:false,modifiers:egui::Modifiers::NONE }]),
    ] {
        let mut out=ctx.run_ui(egui::RawInput { screen_rect:Some(screen),focused:true,time:Some(time),events,..Default::default() }, |ui| {
            settings(ui,&p,&mut selected);
        });
        out.textures_delta.clear();
    }
    assert_eq!(selected,"timeline");
}
