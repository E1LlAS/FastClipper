//! Optional timeline-first editor. Only layout and widget routing live here.
use super::*;

const PREVIEW: &str = "timeline_first_preview";
const INSPECTOR: &str = "timeline_first_inspector";
const PREVIEW_TABS: &[&str] = &["Исходник","Результат"];
const INSPECTOR_TABS: &[&str] = &["Инструменты","Клип"];
const INSPECTOR_MIN_WIDTH: f32 = 304.0;
const STAGE_MIN_WIDTH: f32 = 236.0;
const GAP: f32 = 8.0;
const PANE_GAP: f32 = 12.0;
const MIN_PREVIEW: f32 = 100.0;
const MIN_TRACKS: f32 = 42.0;
const DRAWER_OPEN: &str = "Открыть инспектор";
const DRAWER_CLOSE: &str = "Свернуть инспектор";

const TOOL_GAP: f32 = 5.0;
const SYMBOL_W: f32 = w::CTL_H + 4.0;

#[derive(Clone, Copy)]
struct ToolbarPlan {
    full_trim: bool,
    full_cut: bool,
    full_stop: bool,
    full_reset: bool,
    left_w: f32,
    right_w: f32,
    clock_w: f32,
    play_w: f32,
    second_row: bool,
}

impl ToolbarPlan {
    fn measure(ui: &Ui, p: &Pal, width: f32, duration: f64) -> Self {
        let fit = |labels: &[&str]| labels.iter().map(|s| w::button_width(ui,s)).fold(0.,f32::max);
        let play_w=fit(&["Смотреть","Пауза"]).max(110.);
        let cut=fit(&["Вырезать кусок","Вернуть кусок"]);
        let trim=fit(&["Начало здесь"])+fit(&["Конец здесь"]);
        let fixed=play_w+fit(&["Звук"])+fit(&["Ещё"])+TOOL_GAP*7.;
        let end=t_fmt(duration);
        // Current time never gains digits beyond total. Reserve the widest
        // repeated digit in this font, so the clock does not resize while playing.
        let clock_w=('0'..='9').map(|digit| {
            let time: String=end.chars().map(|c|if c.is_ascii_digit(){digit}else{c}).collect();
            ui.painter().layout_no_wrap(format!("{time} / {time}"),w::fb(w::T_HINT),p.text).size().x
        }).fold(0.,f32::max).ceil()+4.;
        let zoom=fit(&["+"])+fit(&["−"]);
        for (full_trim,full_cut,full_stop,full_reset) in [
            (true,true,true,true),
            (false,true,false,true),
            (false,true,false,false),
            (false,false,false,false),
        ] {
            let left_w=fixed+if full_trim {trim} else {SYMBOL_W*2.}
                +if full_cut {cut} else {SYMBOL_W}
                +if full_stop {fit(&["Стоп звука"])} else {SYMBOL_W};
            let right_w=clock_w+zoom+if full_reset {fit(&["Вся шкала"])} else {SYMBOL_W};
            let right_w=right_w+TOOL_GAP*4.;
            let second_row=left_w+GAP+right_w>width;
            if !second_row || !full_trim&&!full_cut&&!full_stop&&!full_reset {
                return Self {full_trim,full_cut,full_stop,full_reset,left_w,right_w,clock_w,play_w,second_row};
            }
        }
        unreachable!("the last plan can always use two explicit rows")
    }

    fn height(self) -> f32 { w::CTL_H+if self.second_row {w::CTL_H+TOOL_GAP} else {0.} }

    fn regions(self, area: Rect) -> (Rect, Rect) {
        let left=Rect::from_min_size(area.min,vec2(if self.second_row {area.width()}else{self.left_w},w::CTL_H));
        let right=if self.second_row {
            Rect::from_min_max(pos2(area.left(),area.bottom()-w::CTL_H),area.max)
        } else {
            Rect::from_min_max(pos2(left.right()+GAP,area.top()),area.max)
        };
        (left,right)
    }
}

#[derive(Clone, Copy)]
struct WorkspaceGeometry {
    stage: Rect,
    dock: Rect,
    cut: Rect,
    overlay: bool,
}

fn workspace_geometry(area: Rect, toolbar_height: f32) -> WorkspaceGeometry {
    // The pinned timeline stays put while the pointer, playback and zoom change.
    // Scrolling only affects tracks, never the ruler/toolbar/preview.
    let available = area.height().max(0.0);
    let preferred = (available * 0.26).clamp(67., 165.);
    let lanes = preferred.min((available - MIN_PREVIEW - tracks::RULER_HEIGHT - toolbar_height - GAP*4.).max(MIN_TRACKS));
    let cut_h = (lanes + tracks::RULER_HEIGHT + toolbar_height + GAP*2.).min(available);
    let upper = Rect::from_min_max(area.min, pos2(area.right(),(area.bottom()-cut_h-GAP).max(area.top())));
    let cut = Rect::from_min_max(pos2(area.left(),area.bottom()-cut_h),area.max);
    let split = upper.width() >= STAGE_MIN_WIDTH + PANE_GAP + INSPECTOR_MIN_WIDTH;
    // Leave the preview's coordinates and fit unchanged when the sheet opens.
    // Compact windows use the actual editor width rather than the monitor's width.
    let dock_w = if split {
        (upper.width()*0.32).clamp(INSPECTOR_MIN_WIDTH, 424.)
            .min(upper.width()-STAGE_MIN_WIDTH-PANE_GAP)
    } else {
        (upper.width()*0.70).clamp(INSPECTOR_MIN_WIDTH, 424.).min(upper.width().max(0.))
    };
    let dock = Rect::from_min_max(pos2(upper.right()-dock_w,upper.top()),upper.max);
    let stage = if split {Rect::from_min_max(upper.min,pos2(dock.left()-PANE_GAP,upper.bottom()))} else {upper};
    WorkspaceGeometry {stage,dock,cut,overlay:!split}
}

#[derive(Clone, Copy)]
pub(super) enum ToolbarIcon { Stop, Fit }

pub(super) fn toolbar_symbol(ui:&mut Ui,p:&Pal,icon:ToolbarIcon,enabled:bool)->egui::Response {
    let enabled=enabled&&ui.is_enabled();
    let (rect,response)=ui.allocate_exact_size(vec2(SYMBOL_W,w::CTL_H),
        if enabled {Sense::click()} else {Sense::hover()});
    let label=match icon {ToolbarIcon::Stop=>"Стоп звука",ToolbarIcon::Fit=>"Вся шкала"};
    w::paint_named_button_frame(ui,p,rect,&response,label,Kind::Soft,enabled);
    if !ui.is_rect_visible(rect) { return response; }
    let center=rect.center();
    let painter=ui.painter_at(rect);
    // Fonts can be changed independently of the theme; these semantic marks
    // must not disappear or turn into font-specific replacement boxes.
    match icon {
        ToolbarIcon::Stop => {
            painter.rect_filled(Rect::from_center_size(center,vec2(11.,11.)),2.,
                if enabled {p.text} else {p.muted});
        }
        ToolbarIcon::Fit => {
            let ink=if enabled {w::accent_glyph_between(p,p.text,p.soft,p.soft_hover,p.soft,false)} else {p.muted};
            let stroke=Stroke::new(1.65,ink);
            let at=|x,y|center+vec2(x,y);
            painter.line_segment([at(-7.,0.),at(7.,0.)],stroke);
            for sign in [-1.,1.] {
                painter.add(egui::Shape::line(vec![at(sign*3.5,-3.5),at(sign*7.,0.),at(sign*3.5,3.5)],stroke));
                painter.line_segment([at(sign*10.,-5.),at(sign*10.,5.)],stroke);
            }
        }
    }
    // The full-size and vector controls share exactly one tooltip at the call site.
    response
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReturnFocus { Inspector, Preview }

fn segment_id(group: &str, item: usize) -> egui::Id { egui::Id::unique(("seg",group)).with(item) }

fn accessible_segments(ui: &mut Ui, p: &Pal, group: &str, items: &[&str], selection: &mut usize) -> bool {
    let changed = w::seg_fit(ui,p,group,items,selection);
    for (i,&label) in items.iter().enumerate() {
        let Some(response)=ui.ctx().read_response(segment_id(group,i)) else { continue; };
        if response.clicked_by(egui::PointerButton::Primary) { response.request_focus(); }
        response.widget_info(||egui::WidgetInfo::selected(egui::Role::RadioButton,response.enabled(),*selection==i,label));
        if response.has_focus() {
            let ink=if *selection==i { p.on_accent } else { p.text };
            ui.painter().rect_stroke(response.rect.shrink(1.0),5.,Stroke::new(1.5,ink),egui::StrokeKind::Inside);
        }
    }
    changed
}

#[derive(Default)]
pub(super) struct Layout {
    pub(super) enabled: bool,
    pub(super) preview: usize,
    pub(super) inspector: bool,
    tab: usize,
    expanded_preview: bool,
    return_focus: Option<ReturnFocus>,
    pub(super) playback_view: Option<egui::Id>,
    pub(super) last_text_focus: Option<egui::Id>,
    pub(super) lane_hint: Option<String>,
    mini_scrub: bool,
    pub(super) reveal_ruler: bool,
    pub(super) ruler: Option<egui::Id>,
    pub(super) lanes: Option<egui::Id>,
    selection: Selection,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Selection {
    time: Option<TimeSel>,
    layer: Option<Layer>,
    subtitle: Option<usize>,
}

impl Layout {
    pub(super) fn owns_playback(&self, id: egui::Id) -> bool {
        [self.ruler,self.lanes,self.playback_view].contains(&Some(id))
    }

    pub(super) fn select(&mut self) {
        if self.enabled && !self.inspector { self.tab = 0; }
    }

    pub(super) fn tool_requested(&mut self, result: bool) {
        if !self.enabled { return; }
        self.inspector = true;
        self.tab = 0;
        self.preview = usize::from(result);
    }

    pub(super) fn show_result(&mut self) {
        if self.enabled {
            self.preview = 1;
        }
    }

    pub(super) fn open_clip(&mut self) {
        if self.enabled {
            self.inspector = true;
            self.tab = 1;
        }
    }

    pub(super) fn new_clip(&mut self) {
        self.inspector = false;
        self.tab = 0;
        self.expanded_preview = false;
        self.return_focus = None;
        self.playback_view = None;
        self.last_text_focus = None;
        self.lane_hint = None;
        self.mini_scrub = false;
        self.reveal_ruler = false;
        self.ruler = None;
        self.lanes = None;
        self.selection = Selection::default();
    }
}

impl EditorUi {
    /// Runtime opt-in. Does not change the clip, play position, zoom or saved draft.
    pub fn set_timeline_layout(&mut self, enabled: bool) {
        if self.timeline_first.enabled == enabled { return; }
        self.timeline_first.enabled = enabled;
        self.track_selection = Default::default();
        self.preview_mode(None);
        self.track_drag = None;
        self.magnet = Default::default();
        self.picking_bg = None;
        self.timeline_tools = Default::default();
        if enabled {
            self.timeline_first.new_clip();
        }
    }

    pub(super) fn timeline_first_layout(&mut self, ui: &mut Ui, p: &Pal, now: f64, full: Rect) {
        let mut frame = ui.new_child(egui::UiBuilder::new().scope_id(ui.scope_id().with("timeline_first_editor"))
            .max_rect(full).layout(egui::Layout::top_down(egui::Align::Min)));
        frame.set_clip_rect(full.intersect(ui.clip_rect()));
        frame.spacing_mut().item_spacing.y = if full.height() < 450.0 { 4.0 } else { 6.0 };
        frame_ui::scroll_hint(&mut frame);
        self.sync_timeline_selection();

        self.timeline_first.playback_view = None;
        self.timeline_first.lane_hint = None;
        self.timeline_first_header(&mut frame,p);
        let area=frame.available_rect_before_wrap().intersect(full);
        if self.timeline_first.expanded_preview {
            self.timeline_first.lanes = None;
            self.timeline_mini_ruler(&mut frame,p);
            self.video_transport(&mut frame,p,full.width());
            let stage=frame.available_rect_before_wrap().intersect(full);
            self.timeline_first_stage(&mut frame,p,stage);
        } else {
            let bar_plan=ToolbarPlan::measure(&frame,p,area.width(),self.timeline_length());
            let g=workspace_geometry(area,bar_plan.height());
            self.timeline_first_stage(&mut frame,p,g.stage);
            if self.timeline_first.inspector { self.timeline_first_dock(&mut frame,p,now,g.dock,g.overlay); }
            let mut cut=frame.new_child(egui::UiBuilder::new().scope_id(frame.scope_id().with("timeline_first_cut"))
                .max_rect(g.cut).layout(egui::Layout::top_down(egui::Align::Min)));
            cut.set_clip_rect(g.cut.intersect(frame.clip_rect()));
            cut.spacing_mut().item_spacing.y=GAP;
            let track_height=(g.cut.height()-bar_plan.height()-GAP*2.-tracks::RULER_HEIGHT).max(12.);
            self.timeline_first_lanes(&mut cut,p,track_height);
            self.timeline_first_bar(&mut cut,p,bar_plan);
        }
        frame.advance_cursor_after_rect(full);
    }

    fn timeline_mini_ruler(&mut self,ui:&mut Ui,p:&Pal) {
        let width=ui.available_width();
        let (bar,response)=ui.allocate_exact_size(vec2(width,28.),Sense::click_and_drag());
        self.timeline_first.ruler=Some(response.id);
        let painter=ui.painter_at(bar);
        let l=bar.left()+8.;
        let rr=bar.right()-8.;
        let pixels=(rr-l).max(1.0) as f64;
        let dur=self.timeline_length();
        self.timeline_wheel(ui,&response,l,pixels,dur);
        if response.clicked_by(egui::PointerButton::Primary) { response.request_focus(); }
        let focused=self.timeline_ruler_keys(ui,&response,bar,dur);
        let visible=dur/self.timeline_zoom;
        self.timeline_start=self.timeline_start.clamp(0.0,(dur-visible).max(0.0));
        let from=self.timeline_start;
        let x=|at:f64|l+((at-from)/visible*pixels) as f32;
        let at=|point:Pos2|(from+((point.x-l) as f64/pixels).clamp(0.,1.)*visible).clamp(0.0,dur);
        let held=response.is_pointer_button_down_on() && ui.input(|i|i.pointer.primary_down());
        let release=response.clicked_by(egui::PointerButton::Primary)||response.drag_stopped_by(egui::PointerButton::Primary);
        if (held || release) && let Some(point)=response.interact_pointer_pos() {
            let pos=at(point);
            let source=source_time(pos,self.e.a,&self.e.pauses()).clamp(0.,self.e.dur.max(0.01));
            self.seek_timeline(pos,source,release);
            if release { self.scrub=None; }
            self.timeline_first.mini_scrub=held && !release;
        } else if self.timeline_first.mini_scrub {
            self.timeline_first.mini_scrub=false;
            if let Some(pos)=self.scrub.take() {
                let source=source_time(pos,self.e.a,&self.e.pauses()).clamp(0.,self.e.dur.max(0.01));
                self.seek_timeline(pos,source,true);
                self.scrub=None;
            }
        }
        let position=self.timeline_position();
        let track=Rect::from_min_max(pos2(l,bar.top()+17.),pos2(rr,bar.bottom()-3.));
        painter.rect_filled(track,4.0,p.soft);
        let pauses=self.e.pauses();
        let a=x(inserted_time(self.e.a,self.e.a,&pauses)).clamp(l,rr);
        let b=x(inserted_time(self.e.b,self.e.a,&pauses)).clamp(l,rr);
        if b>a { painter.rect_filled(Rect::from_min_max(pos2(a,track.top()),pos2(b,track.bottom())),4.,p.accent.gamma_multiply(0.85)); }
        for range in self.e.ranges.iter().filter(|range|range.cut) {
            let from=(self.e.a+range.t0).clamp(self.e.a,self.e.b);
            let to=(self.e.a+range.t1).clamp(self.e.a,self.e.b);
            let left=x(inserted_time(from,self.e.a,&pauses)).clamp(a,b);
            let right=x(inserted_time(to,self.e.a,&pauses)).clamp(a,b);
            if right<=left {continue;}
            let gap=Rect::from_min_max(pos2(left,track.top()),pos2(right,track.bottom()));
            painter.rect_filled(gap,1.0,p.field);
            let paint=painter.with_clip_rect(gap);
            let mut px=left-gap.height();
            while px<right {
                paint.line_segment([pos2(px,gap.bottom()),pos2(px+gap.height(),gap.top())],
                    Stroke::new(1.0,Color32::from_white_alpha(120)));
                px+=7.0;
            }
        }
        for (xx,align,s) in [(l,Align2::LEFT_TOP,from),(rr,Align2::RIGHT_TOP,(from+visible).min(dur))] {
            painter.text(pos2(xx,bar.top()),align,t_fmt(s),w::f(10.5),p.text);
        }
        let xx=x(position);
        if (l..=rr).contains(&xx) {
            let points=[pos2(xx,track.top()-4.),pos2(xx,track.bottom()+2.)];
            painter.line_segment(points,Stroke::new(4.0,Color32::from_gray(15)));
            painter.line_segment(points,Stroke::new(2.0,Color32::from_rgb(255,230,223)));
        }
        if focused {
            painter.rect_stroke(bar.shrink(1.0),5.,Stroke::new(1.5,p.text),egui::StrokeKind::Inside);
        }
        response.widget_info(||egui::WidgetInfo::slider(response.enabled(),position,RULER_KEYS));
        response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    }

    pub(super) fn timeline_first_escape(&mut self,ui:&Ui,dialog:bool) -> bool {
        if dialog || self.library.open || self.timeline_tools.open.is_some()
            || ui.ctx().text_edit_focused() || egui::Popup::is_any_open(ui.ctx())
            || self.timeline_first.last_text_focus.is_some_and(|id|ui.memory(|m|m.had_focus_last_frame(id)))
            || !ui.memory(|m|m.is_above_modal_layer(ui.layer_id()))
            || self.line_drag.is_some() || self.track_drag.is_some() || self.out_drag.is_some()
            || self.track_selection.many && self.track_selection.owns_focus(ui)
            || !(self.timeline_first.expanded_preview || self.timeline_first.inspector) {
            return false;
        }
        if !ui.input_mut(|i|i.focused && i.consume_key(egui::Modifiers::NONE,egui::Key::Escape)) {
            return false;
        }
        if self.timeline_first.expanded_preview {
            self.timeline_first.expanded_preview = false;
            self.timeline_first.mini_scrub = false;
            self.preview_mode(None);
            self.timeline_first.return_focus = Some(ReturnFocus::Preview);
        } else {
            self.timeline_first.inspector = false;
            self.timeline_first.return_focus = Some(ReturnFocus::Inspector);
        }
        ui.ctx().request_repaint();
        true
    }

    fn timeline_first_lanes(&mut self, ui: &mut Ui, p: &Pal, track_height: f32) {
        // The scroll thumb floats in its own reserved strip. Opening it does
        // not move the time origin or alter drag and zoom geometry.
        let width = (ui.available_width()-14.).max(40.);
        let gutter = self.timeline_layout_gutter();
        let area = Rect::from_min_size(ui.cursor().min,vec2(width,tracks::RULER_HEIGHT));
        let ruler_area = Rect::from_min_max(area.min+vec2(gutter,0.),area.max);
        let mut ruler_ui = ui.new_child(egui::UiBuilder::new().scope_id(ui.scope_id().with("timeline_first_ruler")).max_rect(ruler_area));
        ruler_ui.set_clip_rect(ruler_area.intersect(ui.clip_rect()));
        let (_,response) = ruler_ui.allocate_exact_size(ruler_area.size(),Sense::click_and_drag());
        let tag = Rect::from_min_max(area.min,pos2(ruler_area.left()-3.,area.bottom()));
        ui.painter_at(tag).text(tag.left_top()+vec2(4.,1.),Align2::LEFT_TOP,"Дорожки",w::f(11.),p.text);
        ui.painter_at(tag).text(tag.left_bottom()+vec2(4.,-7.),Align2::LEFT_BOTTOM,"Видео",w::fb(11.),p.text);
        ui.advance_cursor_after_rect(area);
        egui::ScrollArea::vertical().id_salt("timeline_first_lanes")
            .max_height(track_height).min_scrolled_height(track_height)
            .auto_shrink([false,false]).show(ui, |ui| {
                self.timeline_panel_with_ruler(ui,p,width,Some(tracks::PinnedRuler { ui:&mut ruler_ui,response }));
            });
    }

    fn timeline_first_bar(&mut self, ui: &mut Ui, p: &Pal, plan: ToolbarPlan) {
        let active=self.timeline_tools.open;
        let width=ui.available_width();
        let top=ui.available_rect_before_wrap().min;
        let area=Rect::from_min_size(top,vec2(width,plan.height()));
        // Fixed non-overlapping child rectangles, not competing LTR/RTL
        // layouts. Zoom and clock are reserved before any action is drawn.
        let (left,right)=plan.regions(area);
        let row=egui::Layout::left_to_right(egui::Align::Center);
        let mut actions=ui.new_child(egui::UiBuilder::new().scope_id(ui.scope_id().with("timeline_action_row"))
            .max_rect(left).layout(row));
        actions.set_clip_rect(left.intersect(ui.clip_rect()));
        actions.spacing_mut().item_spacing.x=TOOL_GAP;
        let play=if self.watching() {"Пауза"} else {"Смотреть"};
        if w::button_exact(&mut actions,p,play,Kind::Accent,plan.play_w).on_hover_text("Пробел").clicked() { self.toggle_play(); }
        if w::button_compact(&mut actions,p,"Начало здесь",Kind::Soft,!plan.full_trim)
            .on_hover_text("Клип начнётся здесь. Со шкалы: F6 → Shift + Home").clicked() { self.mark_trim_here(true); }
        if w::button_compact(&mut actions,p,"Конец здесь",Kind::Soft,!plan.full_trim)
            .on_hover_text("Клип закончится здесь. Со шкалы: F6 → Shift + End").clicked() { self.mark_trim_here(false); }
        self.video_action_buttons_compact(&mut actions,p,active,!plan.full_cut,true,!plan.full_stop);

        let mut seek=ui.new_child(egui::UiBuilder::new().scope_id(ui.scope_id().with("timeline_seek_row"))
            .max_rect(right).layout(row));
        seek.set_clip_rect(right.intersect(ui.clip_rect()));
        seek.spacing_mut().item_spacing.x=TOOL_GAP;
        let clock=format!("{} / {}",t_fmt(self.timeline_position()),t_fmt(self.timeline_length()));
        let (clock_rect, clock_resp)=seek.allocate_exact_size(vec2(plan.clock_w,w::CTL_H),Sense::hover());
        seek.painter_at(clock_rect).text(clock_rect.center(),Align2::CENTER_CENTER,&clock,w::fb(w::T_HINT),p.text);
        clock_resp.widget_info(||egui::WidgetInfo::labeled(egui::Role::Label,true,format!("Текущее положение / длина шкалы: {clock}")));
        clock_resp.on_hover_text("Текущее положение / длина всей шкалы");

        let extra=(right.width()-plan.right_w).max(0.);
        if extra>=38. { self.timeline_first_overview(&mut seek,p,extra); }
        else { seek.add_space(extra); }
        let zoomed=self.timeline_zoom>1.001;
        let reset=if plan.full_reset {w::button_dim(&mut seek,p,"Вся шкала",Kind::Soft,zoomed,false)}
            else {toolbar_symbol(&mut seek,p,ToolbarIcon::Fit,zoomed)};
        if reset.on_hover_text("Вся шкала · вернуть полный масштаб").clicked() && zoomed {
            self.timeline_zoom=1.;
            self.timeline_start=0.;
        }
        if w::button_dim(&mut seek,p,"−",Kind::Soft,zoomed,false)
            .on_hover_text("Отдалить шкалу · Ctrl −").clicked() && zoomed {
            self.zoom_timeline(1./1.5,self.timeline_position(),None);
        }
        if w::button(&mut seek,p,"+",Kind::Soft).on_hover_text("Приблизить шкалу у курсора · Ctrl +").clicked() {
            self.zoom_timeline(1.5,self.timeline_position(),None);
        }
        ui.advance_cursor_after_rect(area);
        self.video_action_modal(ui,p,active);
    }

    fn timeline_first_overview(&mut self, ui:&mut Ui,p:&Pal,width:f32) {
        let (bar,pan)=ui.allocate_exact_size(vec2(width,w::CTL_H),Sense::click_and_drag());
        let dur=self.timeline_length();
        let window=dur/self.timeline_zoom;
        let extra=(dur-window).max(0.);
        let handle=(width/self.timeline_zoom as f32).max(13.).min(width);
        let travel=(width-handle).max(1.);
        let center=bar.left()+0.5*handle+travel*(self.timeline_start/extra.max(0.001)) as f32;
        let id=pan.id.with("overview_grab");
        if self.timeline_zoom>1.001 && (pan.is_pointer_button_down_on() || pan.clicked()) {
            if let Some(pp)=pan.interact_pointer_pos() {
                let origin=ui.input(|i|i.pointer.press_origin()).unwrap_or(pp);
                let offset=ui.ctx().data_mut(|d|*d.get_temp_mut_or_insert_with::<f32>(id,||
                    if (origin.x-center).abs()<handle/2. {origin.x-center} else {0.}));
                let target=(pp.x-offset-bar.left()-handle/2.)/travel;
                self.timeline_start=target.clamp(0.,1.) as f64*extra;
            }
        } else {
            ui.ctx().data_mut(|d|d.remove::<f32>(id));
            if pan.clicked() && let Some(point)=pan.interact_pointer_pos() {
                let pos=(((point.x-bar.left())/width).clamp(0.,1.) as f64)*dur;
                let source=source_time(pos,self.e.a,&self.e.pauses()).clamp(0.,self.e.dur.max(0.01));
                self.seek_timeline(pos,source,true);
                self.scrub=None;
            }
        }
        if pan.double_clicked() && self.timeline_zoom>1.001 {
            self.timeline_start=(self.timeline_position()-window*0.5).clamp(0.,extra);
        }
        let painter=ui.painter_at(bar);
        let rail=Rect::from_center_size(bar.center(),vec2(width,8.));
        painter.rect_filled(rail,4.,p.soft);
        if self.timeline_zoom>1.001 {
            painter.rect_filled(Rect::from_center_size(pos2(center,bar.center().y),vec2(handle,12.)),5.,
                if pan.hovered()||pan.dragged() {p.accent} else {p.muted});
        }
        let at=bar.left()+width*(self.timeline_position()/dur.max(0.001)).clamp(0.,1.) as f32;
        painter.line_segment([pos2(at,bar.center().y-7.),pos2(at,bar.center().y+7.)],Stroke::new(2.,p.live));
        pan.widget_info(||egui::WidgetInfo::slider(pan.enabled(),self.timeline_start,"Обзор шкалы"));
        if pan.clicked_by(egui::PointerButton::Primary) {pan.request_focus();}
        if pan.has_focus() && !ui.ctx().text_edit_focused() {
            if ui.input_mut(|i|i.consume_key(egui::Modifiers::NONE,egui::Key::Enter)) {
                self.timeline_start=(self.timeline_position()-window*0.5).clamp(0.,extra);
            }
            painter.rect_stroke(bar.shrink(1.),5.,Stroke::new(1.3,p.text),egui::StrokeKind::Inside);
        }
        pan.on_hover_text("Обзор всей записи. Тяни за видимый отрезок; двойной клик или Enter переносит шкалу к курсору.");
    }

    fn timeline_first_header(&mut self, ui: &mut Ui, p: &Pal) {
        let expanded = self.timeline_first.expanded_preview;
        ui.horizontal_wrapped(|ui| {
            let previous = self.timeline_first.preview;
            let changed = accessible_segments(ui,p,PREVIEW,PREVIEW_TABS,&mut self.timeline_first.preview);
            if changed && previous != self.timeline_first.preview {
                self.preview_mode(None);
                self.banner_previews.clear();
                self.picking_bg = None;
            }
            let enlarge = w::button(ui,p,if expanded { "К дорожкам" } else { "Увеличить превью" },Kind::Soft)
                .on_hover_text(if expanded { "Вернуться к шкале и дорожкам · Esc" } else { "Открыть кадр на всю рабочую область. Esc вернёт к дорожкам." });
            if self.timeline_first.return_focus == Some(ReturnFocus::Preview) {
                self.timeline_first.return_focus = None;
                enlarge.request_focus();
            }
            if enlarge.clicked() {
                self.timeline_first.expanded_preview = !expanded;
                self.timeline_first.mini_scrub = false;
                self.preview_mode(None);
                self.timeline_first.return_focus = Some(ReturnFocus::Preview);
            }
            if !expanded {
                let shown=self.timeline_first.inspector;
                let slot=w::button_width(ui,DRAWER_OPEN).max(w::button_width(ui,DRAWER_CLOSE));
                let toggle=w::button_exact(ui,p,if shown { DRAWER_CLOSE } else { DRAWER_OPEN },Kind::Soft,slot)
                    .on_hover_text(if shown { "Свернуть панель инструментов и параметров · Esc" }
                        else { "Открыть инструменты выбранной дорожки и параметры клипа" });
                if self.timeline_first.return_focus == Some(ReturnFocus::Inspector) {
                    self.timeline_first.return_focus = None;
                    toggle.request_focus();
                }
                if toggle.clicked() {
                    self.timeline_first.inspector = !shown;
                    toggle.request_focus();
                }
            }
            // The Director stays visible even when the inspector is closed.
            if self.exporting.is_none() || self.director.running() {
                self.director_controls(ui,p,true);
            }
        });
        // A status update should never shove the preview or ruler down a line.
        if !expanded {
            let width=ui.available_width();
            ui.allocate_ui_with_layout(vec2(width,16.),egui::Layout::left_to_right(egui::Align::Center),|ui|{
                if self.exporting.is_none() || self.director.running() { self.director_status(ui,p); }
            });
        }
    }

    fn timeline_first_stage(&mut self, ui: &mut Ui, p: &Pal, area: Rect) {
        if area.height()<18. || area.width()<90. {return;}
        let mut view=ui.new_child(egui::UiBuilder::new().scope_id(ui.scope_id().with("timeline_preview_surface")).max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Min)));
        view.set_clip_rect(area.intersect(ui.clip_rect()));
        if self.timeline_first.preview==0 {self.source_cell(&mut view,p,area.width(),area.height());}
        else {self.result_cell(&mut view,p,area.width(),area.height(),true);}
        self.sync_timeline_selection();
    }

    fn timeline_first_dock(&mut self, ui:&mut Ui,p:&Pal,now:f64,details:Rect,overlay:bool) {
        let visible=details.intersect(ui.clip_rect());
        if visible.height()<36. || visible.width()<90. {return;}
        let id=ui.scope_id().with("timeline_inspector_surface");
        // Claim only the sheet's own area. The ruler, transport and uncovered
        // preview stay interactive, and a blank part of the sheet cannot select
        // something in the source preview behind it.
        if overlay {
            ui.interact(visible,id.with("shield"),Sense::CLICK | Sense::DRAG);
        }
        let painter=ui.painter_at(visible);
        painter.rect_filled(details,9.,p.card);
        if p.glass {
            w::paint_glass_backdrop(&painter,details,p);
            w::paint_main_surface(&painter,details,p,9);
        } else {
            painter.rect_stroke(details,9.,Stroke::new(1.0,p.border),egui::StrokeKind::Inside);
        }

        // Keep the tab strip pinned. This is the only scroll area in the sheet;
        // it does not participate in sizing the preview or the main timeline.
        let inner=details.shrink2(vec2(8.,5.));
        let mut detail=ui.new_child(egui::UiBuilder::new().scope_id(id)
            .max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
        detail.set_clip_rect(inner.intersect(visible));
        accessible_segments(&mut detail,p,INSPECTOR,INSPECTOR_TABS,&mut self.timeline_first.tab);
        let room=detail.available_height();
        if room<=1. {return;}
        egui::ScrollArea::vertical().id_salt(("timeline_inspector_page",self.timeline_first.tab))
            .max_height(room).min_scrolled_height(room).auto_shrink([false,false]).show(&mut detail, |ui| {
                let width=(ui.available_width()-12.0).max(90.0);
                if self.timeline_first.tab==0 {self.tool_panel(ui,p,width,now);}
                else {w::panel(p).show(ui,|ui|{ui.set_width(width); self.output_controls(ui,p);});}
            });
    }

    fn sync_timeline_selection(&mut self) {
        let next = Selection { time: self.time_sel, layer: self.e.layer, subtitle: self.sub_sel };
        if self.timeline_first.selection != next {
            self.timeline_first.selection = next;
            if next.time.is_some() || next.layer.is_some() {
                self.timeline_first.select();
            }
        }
    }
}

#[cfg(test)]
mod drawer_geometry_tests {
    use super::*;

    #[test]
    fn uses_actual_available_width_and_keeps_the_sheet_above_the_cut_dock() {
        for (width,height,overlay) in [(1320.,640.,false),(720.,305.,false),(580.,305.,false),(535.,305.,true),(360.,300.,true)] {
            let outer=Rect::from_min_size(pos2(11.,23.),vec2(width,height));
            let g=workspace_geometry(outer,w::CTL_H);
            assert_eq!(g.overlay,overlay,"{width}×{height}");
            assert!(outer.contains_rect(g.stage) && outer.contains_rect(g.dock) && outer.contains_rect(g.cut));
            assert_eq!(g.cut.width(),width,"drawer must not consume lane width");
            assert!(g.dock.bottom()<=g.cut.top()-GAP && g.stage.bottom()<=g.cut.top()-GAP);
            assert!(g.dock.height()>=100.,"a short pane still needs room for its tabs and an actionable control");
            if overlay {
                assert_eq!(g.stage.width(),width);
                assert!(g.stage.contains_rect(g.dock));
            } else {
                assert!(g.dock.left()-g.stage.right()>=PANE_GAP);
                assert!(g.stage.width()>=STAGE_MIN_WIDTH);
            }
        }
    }

    #[test]
    fn toolbar_reserves_nonoverlapping_actions_zoom_and_clock_even_for_long_recordings() {
        let ctx=egui::Context::default();
        w::setup_fonts(&ctx);
        let p=w::palette("dark");
        let mut frame=ctx.run_ui(Default::default(),|ui| {
            for width in [535.,590.,694.,735.,758.,1000.,1330.] {
                for duration in [10.,3690.,123456.] {
                    let plan=ToolbarPlan::measure(ui,&p,width,duration);
                    let area=Rect::from_min_size(pos2(7.,11.),vec2(width,plan.height()));
                    let (left,right)=plan.regions(area);
                    assert!(area.contains_rect(left) && area.contains_rect(right));
                    assert!(!left.intersects(right),"{width}: {left:?} intersects {right:?}");
                    assert!(left.width()+0.001>=plan.left_w && right.width()+0.001>=plan.right_w,
                        "{width}: planned groups exceed the available space");
                    assert!(plan.clock_w>40.);
                }
            }
        });
        frame.textures_delta.clear();
    }

    #[test]
    fn compact_toolbar_marks_are_painted_when_enabled_and_disabled() {
        let ctx=egui::Context::default();
        for theme in ["dark","light","glass_dark","glass_light"] {
            let p=w::palette(theme);
            for enabled in [false,true] {
                let mut rects=None;
                let mut frame=ctx.run_ui(Default::default(),|ui| {
                    let stop=toolbar_symbol(ui,&p,ToolbarIcon::Stop,enabled);
                    let fit=toolbar_symbol(ui,&p,ToolbarIcon::Fit,enabled);
                    for r in [&stop,&fit] {
                        assert_eq!(r.rect.size(),vec2(SYMBOL_W,w::CTL_H));
                        assert_eq!(r.sense.senses_click(),enabled);
                    }
                    rects=Some((stop.rect,fit.rect));
                });
                frame.textures_delta.clear();
                let (stop,fit)=rects.unwrap();
                assert!(frame.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r)
                    if r.rect.center()==stop.center() && r.rect.size()==vec2(11.,11.)
                    && r.fill==if enabled {p.text} else {p.muted})));
                assert!(frame.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::LineSegment{points,stroke}
                    if points[0]==fit.center()+vec2(-7.,0.) && points[1]==fit.center()+vec2(7.,0.)
                    && stroke.color!=egui::Color32::TRANSPARENT)));
            }
        }
    }

    #[test]
    fn choosing_a_lane_while_clip_properties_are_open_does_not_change_the_drawer_tab() {
        let mut layout=Layout { enabled:true, ..Default::default() };
        layout.open_clip();
        layout.select();
        assert_eq!(layout.tab,1);
        assert!(layout.inspector);
        layout.tool_requested(true);
        assert_eq!((layout.tab,layout.preview),(0,1));
        layout.inspector=false;
        layout.select();
        assert!(!layout.inspector,"scrubbing or selecting an object must not reopen the sheet");
    }
}
