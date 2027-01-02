use super::*;
use egui::{Event, Key, PointerButton, RawInput};

fn editor() -> EditorUi {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let store = Arc::new(std::sync::Mutex::new(store::Store { cfg: Default::default(), clips:vec![] }));
    let mut ed = EditorUi::new(store.clone(),Engine::new(store,crossbeam_channel::unbounded().0),ctx);
    ed.e.dur = 10.;
    ed.e.b = 10.;
    ed.player.pos = 1.;
    ed.text_input = "Важный момент".into();
    ed.add_text_at_cursor();
    assert_eq!(ed.e.texts.len(),1);
    ed
}

fn frame(ed:&mut EditorUi, events:Vec<Event>, widget:impl FnMut(&mut EditorUi,&mut Ui)) {
    let input = RawInput { screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(516.,600.))),events,..Default::default() };
    let mut widget = widget;
    ed.ctx.clone().run_ui(input,|ui| {
        ed.hotkeys(ui);
        widget(ed,ui);
    }).textures_delta.clear();
}

fn button(pos:Pos2,pressed:bool) -> Event {
    Event::PointerButton { pos,button:PointerButton::Primary,pressed,modifiers:Default::default() }
}

fn enter() -> Event {
    Event::Key { key:Key::Enter, physical_key:None, pressed:true, repeat:false, modifiers:Default::default() }
}

fn drag(ed:&mut EditorUi, widget:impl Fn(&mut EditorUi,&mut Ui), from:Pos2,to:Pos2) {
    frame(ed,vec![],&widget);
    frame(ed,vec![Event::PointerMoved(from), button(from,true)],&widget);
    frame(ed,vec![Event::PointerMoved(to)],&widget);
    frame(ed,vec![button(to,false)],widget);
}

#[test]
fn text_and_blur_keyboard_edits_start_end_and_duration() {
    let mut ed = editor();
    ed.add_blur([0.,0.,0.5,0.5]);
    ed.e.dur = 4000.;
    ed.e.b = 4000.;
    for layer in [Layer::Text(0), Layer::Blur(0)] {
        ed.select_overlay(layer);
        let mut fields = [Rect::NOTHING;3];
        let mut render = |ed:&mut EditorUi,events| {
            frame(ed,events,|ed,ui| {
                ui.set_width(290.);
                fields = ed.overlay_times(ui,&w::palette("dark"),layer);
                assert!(ui.min_rect().right() <= 290.5, "{:?}",ui.min_rect());
            });
            fields
        };
        for (row,input,expected) in [
            (0,"2,25",(2.25,4.0)), (1,"0:07,50",(2.25,7.5)), (2,"2.75",(2.25,5.)),
            (0,"1:00:02.30",(3602.30,3605.05)),(1,"1:00:10",(3602.30,3610.)),
        ] {
            let at = render(&mut ed,vec![])[row].center();
            render(&mut ed,vec![Event::PointerMoved(at),button(at,true)]);
            render(&mut ed,vec![button(at,false)]);
            render(&mut ed,vec![Event::Text(input.into())]);
            render(&mut ed,vec![enter()]);
            let (a,b) = ed.timing(layer).unwrap().bounds(4000.);
            assert!((a-expected.0).abs()<0.0001 && (b-expected.1).abs()<0.0001, "{layer:?} {input} got {a}..{b}");
        }
    }
}

#[test]
fn text_enter_edits_without_duplicate() {
    let mut ed = editor();
    let draw = |ed:&mut EditorUi,ui:&mut Ui| {
        ui.set_width(326.);
        ed.tool_texts(ui,&w::palette("dark"));
        assert!(ui.min_rect().right() <= 326.5,"{:?}",ui.min_rect());
    };
    frame(&mut ed,vec![],draw);
    let pos = pos2(42.,15.);
    frame(&mut ed,vec![Event::PointerMoved(pos),button(pos,true)],draw);
    frame(&mut ed,vec![button(pos,false)],draw);
    frame(&mut ed,vec![Event::Text("!".into())],draw);
    frame(&mut ed,vec![enter()],draw);
    assert_eq!(ed.e.texts.len(),1);
    assert!(ed.e.texts[0].text.contains('!'));
}

// Use the visible lane itself: an empty subtitle track has no screen row.
fn lane_y(ed: &EditorUi, kind: Lane, index: usize) -> f32 {
    let area = Rect::from_min_size(Pos2::ZERO, vec2(516., ed.line_h()));
    ed.video_rows(area).iter()
        .find(|row| row.kind == kind && row.index == Some(index))
        .expect("expected a visible track")
        .rect.center().y
}

#[test]
fn chat_both_edges_and_middle_move_the_whole_group() {
    use crate::chat_lines::{ChatGroup, ChatLine};
    let mut ed = editor();
    let mut group = ChatGroup { seconds: 2., ..Default::default() };
    for at in [1., 2.] {
        let line = ChatLine::new(at, "Guest", "Hello", None).unwrap();
        assert!(group.push(&mut ed.e.texts[0].at, at, line));
    }
    ed.e.texts[0].length = Some(group.length());
    ed.e.texts[0].chat = Some(group.clone());
    let draw = |ed:&mut EditorUi, ui:&mut Ui| ed.timeline(ui, &w::palette("dark"), 516.);
    let y = lane_y(&ed, Lane::Text, 0);
    let point = |second: f32| pos2(8. + 50. * second, y);
    // 1..4 → 3..6 → 4..7 → 2..5. Edges must not resize the group.
    for (from, to, start) in [(1., 3., 3.), (6., 7., 4.), (5., 3., 2.)] {
        drag(&mut ed, draw, point(from), point(to));
        let text = &ed.e.texts[0];
        assert_eq!(ed.e.layer, Some(Layer::Text(0)));
        assert_eq!(text.at, start);
        assert_eq!(text.length, Some(3.));
        assert_eq!(text.chat.as_ref(), Some(&group));
    }
}

#[test]
fn moving_a_clipped_chat_preserves_the_hidden_part_and_full_duration() {
    let timing = Timing { at: -2., length: Some(5.) };
    assert_eq!(timing.move_chat(0., 10.), timing);
    assert_eq!(timing.move_chat(1., 10.), Timing { at: -1., ..timing });
    assert_eq!(timing.move_chat(9., 10.), Timing { at: 5., ..timing });
    let long = Timing { at: 0., length: Some(14.) };
    assert_eq!(long.move_chat(-2., 10.), Timing { at: -2., ..long });
    assert_eq!(long.move_chat(-9., 10.), Timing { at: -4., ..long });
}

#[test]
fn move_resize_overlay_zoom_trim_and_undo() {
    let mut ed = editor();
    ed.add_blur([0.,0.,0.4,0.6]);
    ed.commit_step();
    let draw = |ed:&mut EditorUi,ui:&mut Ui| ed.timeline(ui,&w::palette("dark"),516.);
    for (layer,kind) in [(Layer::Text(0),Lane::Text),(Layer::Blur(0),Lane::Blur)] {
        let y = lane_y(&ed,kind,0);
        assert_eq!(ed.timing(layer).unwrap().bounds(10.),(1.,4.));
        let p = |t:f32|pos2(8.+50.*t,y);
        for (from,to,want) in [(2.,5.,(4.,7.)),(7.,8.5,(4.,8.5)),(4.,2.,(2.,8.5)),(5.,9.5,(3.5,10.))] {
            drag(&mut ed,draw,p(from),p(to));
            assert_eq!(ed.timing(layer).unwrap().bounds(10.),want,"{layer:?}, {from} -> {to}");
            assert_eq!(ed.e.layer,Some(layer));
        }
        ed.timeline_zoom = 2.;
        ed.timeline_start = 3.;
        drag(&mut ed,draw,pos2(108.,y),pos2(58.,y));
        assert_eq!(ed.timing(layer).unwrap().bounds(10.),(3.,9.5));
        ed.timeline_zoom = 1.;
        ed.timeline_start = 0.;
        ed.commit_step();
        ed.undo_step();
        assert_eq!(ed.timing(layer).unwrap().bounds(10.),(1.,4.));
        ed.redo_step();
        assert_eq!(ed.timing(layer).unwrap().bounds(10.),(3.,9.5));
    }
    ed.move_start(5.);
    for layer in [Layer::Text(0),Layer::Blur(0)] {
        assert_eq!(ed.timing(layer).unwrap().bounds(5.),(0.,4.5));
    }
    ed.move_start(0.);
    let json = serde_json::to_string(&ed.e).unwrap();
    let recovered:Edit = serde_json::from_str(&json).unwrap();
    assert_eq!(recovered.blurs[0].at,3.);
    assert_eq!(recovered.texts[0].at,3.);
    assert_eq!(recovered.blurs[0].length,Some(6.5));
    assert_eq!(recovered.texts[0].length,Some(6.5));
    let time = ed.timing(Layer::Text(0)).unwrap();
    assert!(!time.active(&ed.e,2.99) && time.active(&ed.e,3.) && !time.active(&ed.e,9.5));
}

#[test]
fn adjacent_lane_boundaries_never_pick_another_layers_index() {
    let mut ed = editor();
    let draw = |ed:&mut EditorUi,ui:&mut Ui| ed.timeline(ui,&w::palette("dark"),516.);
    let at = |y|pos2(108.,y);
    drag(&mut ed,draw,at(100.),pos2(158.,100.));
    assert_eq!(ed.e.texts[0].at,2.);
    ed.e.subs.push(subs::Phrase {translation: None, speaker: 0, text:"Фраза".into(), t0:1., t1:4.});
    drag(&mut ed,draw,at(136.),pos2(158.,136.));
    assert_eq!(ed.e.subs[0].t0,2.);
    ed.e.texts.clear();
    ed.e.banners.push(ed.bn_next.clone());
    drag(&mut ed,draw,at(72.),pos2(158.,72.));
    assert_eq!(ed.e.layer,Some(Layer::Banner(0)));
}

#[test]
fn draw_move_resize_and_delete_region_in_result_view() {
    let mut ed = editor();
    ed.tool = BLUR_TOOL;
    let draw = |ed:&mut EditorUi,ui:&mut Ui| {
        let (r,resp) = ui.allocate_exact_size(vec2(400.,400.),Sense::click_and_drag());
        ed.result_view(ui,&w::palette("dark"),r,&resp);
    };
    drag(&mut ed,draw,pos2(200.,200.),pos2(100.,100.));
    assert_eq!(ed.e.blurs.len(),1);
    assert_eq!(ed.e.blurs[0].rect,[0.25,0.25,0.5,0.5]);
    drag(&mut ed,draw,pos2(120.,130.),pos2(220.,230.));
    assert_eq!(ed.e.blurs[0].rect,[0.5,0.5,0.75,0.75]);
    drag(&mut ed,draw,pos2(300.,300.),pos2(510.,420.));
    assert_eq!(ed.e.blurs[0].rect,[0.5,0.5,1.,1.]);
    drag(&mut ed,draw,pos2(200.,300.),pos2(100.,300.));
    assert_eq!(ed.e.blurs[0].rect,[0.25,0.5,1.,1.]);
    ed.delete_selected();
    assert!(ed.e.blurs.is_empty());
    assert_eq!(ed.e.texts.len(),1);
}

#[test]
fn track_grip_reorders_without_retiming_and_restores() {
    use edit::VideoTrack::*;
    let mut ed = editor();
    ed.e.banners.push(ed.bn_next.clone());
    ed.e.subs.push(subs::Phrase{translation: None, speaker: 0, t0:1.,t1:4.,text:"Фраза".into()});
    ed.add_blur([0.,0.,0.4,0.6]);
    ed.commit_step();
    let draw = |ed:&mut EditorUi,ui:&mut Ui| ed.timeline_panel(ui,&w::palette("dark"),516.);
    assert_eq!(ed.e.video_tracks(),[Banner(0),Text(0),Subs,Blur(0)]);
    let first = lane_y(&ed,Lane::Banner,0) - 6.;
    let text_y = lane_y(&ed,Lane::Text,0);
    drag(&mut ed,draw,pos2(10.,text_y),pos2(10.,first));
    let order = [Text(0),Banner(0),Subs,Blur(0)];
    assert_eq!(ed.e.video_tracks(),order);
    assert_eq!(ed.e.texts[0].at,1.);
    assert_eq!(ed.e.texts[0].length,Some(3.));
    assert_eq!(ed.player.pos,1.);
    ed.commit_step();
    let reloaded:Edit = serde_json::from_slice(&serde_json::to_vec(&ed.e).unwrap()).unwrap();
    assert_eq!(reloaded.video_tracks(),order);
    ed.undo_step();
    assert_eq!(ed.e.video_tracks(),[Banner(0),Text(0),Subs,Blur(0)]);
    ed.redo_step();
    assert_eq!(ed.e.video_tracks(),order);
    let blur_y = lane_y(&ed,Lane::Blur,0);
    drag(&mut ed,draw,pos2(10.,blur_y),pos2(10.,first));
    assert_eq!(ed.e.video_tracks(),[Blur(0),Text(0),Banner(0),Subs]);
    ed.e.texts.push(ed.e.texts[0].clone());
    ed.e.track_order.insert(0,Text(1));
    ed.select_text(0);
    ed.delete_selected();
    assert_eq!(ed.e.video_tracks(),[Text(0),Blur(0),Banner(0),Subs]);
}

#[test]
fn dragging_blur_above_text_keeps_an_empty_subtitle_slot() {
    use edit::VideoTrack::*;
    let mut ed = editor();
    ed.e.banners.push(ed.bn_next.clone());
    ed.add_blur([0.,0.,0.4,0.6]);
    assert!(ed.e.subs.is_empty());
    let first = lane_y(&ed,Lane::Banner,0) - 6.;
    let blur_y = lane_y(&ed,Lane::Blur,0);
    let draw = |ed:&mut EditorUi,ui:&mut Ui| ed.timeline_panel(ui,&w::palette("dark"),516.);
    drag(&mut ed,draw,pos2(10.,blur_y),pos2(10.,first));
    assert_eq!(ed.e.video_tracks(),[Blur(0),Banner(0),Subs,Text(0)]);
    ed.e.subs.push(subs::Phrase{translation: None, speaker: 0, t0:1.,t1:4.,text:"Фраза".into()});
    let area = Rect::from_min_size(Pos2::ZERO,vec2(516.,ed.line_h()));
    assert!(matches!(ed.video_rows(area)[2].kind,Lane::Sub));
}

#[test]
fn dragging_at_side_of_caption_preserves_grab_point() {
    let mut ed = editor();
    ed.e.mode = "frame".into();
    ed.e.size = (480,270);
    let t = &mut ed.e.texts[0];
    t.text = "Вторая надпись с длинным названием".into();
    (t.x,t.y) = (0.5,0.5);
    let view = |ed:&mut EditorUi,ui:&mut Ui| ed.result_cell(ui,&w::palette("dark"),480.,270.,false);
    drag(&mut ed,view,pos2(138.,135.),pos2(138.,175.));
    let t = &ed.e.texts[0];
    assert!((t.x-0.5).abs() < 0.01, "x={}",t.x);
    assert!((t.y-175./270.).abs() < 0.01, "y={}",t.y);
}

#[test]
fn compact_timeline_omits_only_placeholder_rows() {
    let mut ed = editor();
    let area = Rect::from_min_size(Pos2::ZERO, vec2(516., 400.));
    let regular_height = ed.line_h();
    ed.compact_lanes = true;
    let rows = ed.video_rows(area);
    assert_eq!(ed.line_h(), regular_height - 28.);
    assert_eq!(rows.len(), 1);
    assert!(matches!(rows[0].kind, Lane::Text));
    ed.e.subs.push(crate::subs::Phrase{translation: None, speaker: 0, t0:1.,t1:2.,text:"Тест".into()});
    assert_eq!(ed.line_h(), regular_height - 28. + 36.);
    assert!(matches!(ed.video_rows(area)[1].kind, Lane::Sub));
    ed.e.subs.clear();
    ed.e.banners.push(ed.bn_next.clone());
    assert_eq!(ed.line_h(), regular_height);
    assert_eq!(ed.video_rows(area).len(), 2);
    ed.compact_lanes = false;
    assert_eq!(ed.line_h(), regular_height);
}

#[test]
fn preview_returns_to_same_zoom_and_preserves_a_paused_banner() {
    let mut ed = editor();
    ed.set_tracks_expanded(true);
    ed.tracks_preview = 0;
    ed.timeline_zoom = 2.;
    ed.timeline_start = 1.;
    let banner = Banner { t:1., d:1.5, pause:true, ..ed.bn_next.clone() };
    ed.e.banners.push(banner);
    ed.preview_mode(Some(1));
    let at = 1.75;
    let source = source_time(at, ed.e.a, &ed.e.pauses());
    assert_eq!(source,1.);
    ed.seek_timeline(at,source,true);
    ed.preview_mode(None);
    assert!(ed.tracks_expanded);
    assert_eq!((ed.tracks_preview, ed.timeline_zoom, ed.timeline_start),(0,2.,1.));
    assert_eq!(ed.timeline_position(),at);
    assert_eq!(source_time(3., ed.e.a, &ed.e.pauses()), 1.5);
}

#[test]
fn selected_subtitle_has_inline_times_in_a_short_panel() {
    let mut ed = editor();
    let p = w::palette("dark");
    ed.timeline_test_scene();
    let mut time = 0.;
    let mut render = |ed:&mut EditorUi| {
        time += 0.1;
        let input = RawInput { screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(350.,440.))),
            time: Some(time), ..Default::default() };
        let mut output = ed.ctx.clone().run_ui(input,|ui| {
            egui::ScrollArea::vertical().id_salt("short_tools").auto_shrink([false,false]).show(ui,|ui| {
                ui.set_width(314.);
                ed.tool_subs(ui,&p);
            });
        });
        output.textures_delta.clear();
        output.shapes
    };
    for step in [4,2,3] {
        ed.preview_test_scene(step);
        for _ in 0..5 { render(&mut ed); }
        let shapes = render(&mut ed);
        let mut visible = vec![];
        for item in shapes {
            if let egui::epaint::Shape::Text(t) = item.shape {
                let b = t.visual_bounding_rect();
                if item.clip_rect.expand(1.).contains_rect(b) {
                    visible.push(t.galley.text().to_owned());
                }
            }
        }
        let ph=&ed.e.subs[ed.sub_sel.unwrap()];
        assert!(!visible.iter().any(|x|x.starts_with("Длина ")));
        for time in [ph.t0,ph.t1] {
            let time=w::time_label(time,2);
            let label=time.trim_end_matches(" с");
            assert!(visible.iter().any(|x| x.starts_with(label)), "step {step}, {label}: {visible:?}");
        }
    }
}

#[test]
fn snap_body_both_edges_resize_and_release() {
    let mut ed = editor();
    ed.e.subs = vec![subs::Phrase {translation: None, speaker: 0, t0:5.125,t1:7.,text:"стык".into()}];
    let layer = Layer::Text(0);
    let draw = |ed:&mut EditorUi,ui:&mut Ui| ed.timeline(ui,&w::palette("dark"),516.);
    let pt = |t:f32|pos2(8.+50.*t,86.);
    frame(&mut ed,vec![],draw);
    frame(&mut ed,vec![Event::PointerMoved(pt(2.)),button(pt(2.),true)],draw);
    // Ведём за середину, ловим правым краем начало фразы без округления до сотых.
    frame(&mut ed,vec![Event::PointerMoved(pt(3.04))],draw);
    assert_eq!(ed.snap_guide(ed.line_drag.unwrap()),Some(5.125));
    assert_eq!(ed.timing(layer).unwrap().bounds(10.),(2.125,5.125));
    frame(&mut ed,vec![Event::PointerMoved(pt(3.29))],draw);
    assert_eq!(ed.timing(layer).unwrap().bounds(10.),(2.125,5.125));
    frame(&mut ed,vec![Event::PointerMoved(pt(3.50))],draw);
    assert_eq!(ed.timing(layer).unwrap().bounds(10.),(2.5,5.5));
    assert!(!ed.magnet.engaged());
    frame(&mut ed,vec![button(pt(3.50),false)],draw);
    drag(&mut ed,draw,pt(3.5),pt(6.08));
    assert_eq!(ed.timing(layer).unwrap().bounds(10.),(5.125,8.125));
    drag(&mut ed,draw,pt(8.125),pt(7.08));
    assert_eq!(ed.timing(layer).unwrap().bounds(10.),(5.125,7.));
    drag(&mut ed,draw,pt(5.125),pt(4.));
    drag(&mut ed,draw,pt(4.),pt(5.21));
    assert_eq!(ed.timing(layer).unwrap().bounds(10.),(5.125,7.));
    assert!(ed.line_drag.is_none() && !ed.magnet.engaged());
}

#[test]
fn magnet_zoom_alt_and_timeout_do_not_block_dragging() {
    let mut ed = editor();
    ed.e.ranges = vec![edit::Range {t0:5.,t1:6.,cut:false,beep:0., sound: Default::default()}];
    let layer = Layer::Text(0);
    let d = LineDrag::Overlay(layer,2,0.,ed.timing(layer).unwrap());
    ed.magnet = ed.drag_marks(d);
    assert_eq!(ed.snap_delta(d,4.92,0.,0.005,&[],0.,false),0.);
    assert_eq!(ed.snap_delta(d,4.92,0.,0.02,&[],0.,false)+4.92,5.);
    assert_eq!(ed.snap_delta(d,5.16,0.,0.02,&[],0.8,false)+5.16,5.);
    assert_eq!(ed.snap_delta(d,5.16,0.,0.02,&[],1.1,false),0.);
    assert_eq!(ed.snap_delta(d,4.94,0.,0.02,&[],1.2,false)+4.94,5.);
    assert_eq!(ed.snap_delta(d,4.94,0.,0.02,&[],1.3,true),0.);
    assert!(!ed.magnet.engaged());
    assert_eq!(ed.snap_delta(d,4.04,0.,0.02,&[],1.4,false),0.,"own edge");
}

#[test]
fn magnet_respects_trim_paused_banners_and_subtitle_limits() {
    let mut ed = editor();
    ed.e.a = 1.;
    ed.e.banners = vec![Banner {t:1.,d:2.,pause:true,..ed.bn_next.clone()},
                        Banner {t:4.,d:0.75,pause:false,..ed.bn_next.clone()}];
    ed.e.subs = vec![subs::Phrase {translation: None, speaker: 0, t0:3.,t1:4.,text:"1".into()},subs::Phrase {translation: None, speaker: 0, t0:5.,t1:6.,text:"2".into()}];
    let pauses=ed.e.pauses();
    let d = LineDrag::Sub(0,2,0.);
    ed.magnet = ed.drag_marks(d);
    let t = 4.93+ed.snap_delta(d,4.93,0.,0.02,&pauses,0.,false);
    ed.drag_sub(0,2,t);
    assert_eq!(ed.e.subs[0].t1,5.);
    assert_eq!(ed.snap_guide(d),Some(7.));
    let t = 6.04+ed.snap_delta(d,6.04,0.,0.02,&pauses,1.,false);
    ed.drag_sub(0,2,t);
    assert_eq!(ed.e.subs[0].t1,5.);
    assert_eq!(ed.snap_guide(d),None);
    let banner = LineDrag::Banner(1,0,6.,0.,0.02);
    ed.magnet = ed.drag_marks(banner);
    // Курсор задаётся относительно места захвата. Начало обрезки
    // прибавляется только для положения на общей линейке.
    let cursor = |relative:f64| (relative-6.)/0.02;
    let delta = ed.snap_delta(banner,0.,cursor(3.04),0.02,&pauses,2.,false);
    assert!((delta+0.04).abs()<1e-6);
    drag_banner(&mut ed.e,1,0,3.04+delta,true);
    assert_eq!(ed.e.banners[1].t,1.);
    assert_eq!(ed.snap_guide(banner),Some(4.));
    // Тот же стык при обратном порядке добавления баннеров.
    ed.e.banners.swap(0,1);
    drag_banner(&mut ed.e,0,0,3.,true);
    assert!((ed.e.banners[0].t+ed.e.shift(0)-3.).abs()<1e-8);
    drag_banner(&mut ed.e,0,0,1.,true);
    assert_eq!(ed.e.banners[0].t+ed.e.shift(0),1.);
    ed.e.banners.swap(0,1);
    ed.e.banners[0].t=0.;
    let pauses=ed.e.pauses();
    ed.magnet = ed.drag_marks(banner);
    assert_eq!(ed.snap_delta(banner,0.,cursor(0.04),0.02,&pauses,3.,false),0.);
    assert!(!ed.magnet.engaged(),"unreachable side of a pause at zero");
    let delta = ed.snap_delta(banner,0.,cursor(2.04),0.02,&pauses,3.1,false);
    drag_banner(&mut ed.e,1,0,2.04+delta,true);
    assert_eq!(ed.snap_guide(banner),Some(3.));
}

#[test]
fn stretching_a_pause_skips_targets_that_move_with_it() {
    let mut ed = editor();
    ed.e.subs = vec![subs::Phrase {translation: None, speaker: 0, t0:5.,t1:6.,text:"после".into()}];
    ed.e.banners = vec![Banner {t:1.,d:2.,max:8.,pause:true,..ed.bn_next.clone()}];
    let d = LineDrag::Banner(0,2,3.,0.,0.02);
    let pauses=ed.e.pauses();
    ed.magnet = ed.drag_marks(d);
    assert_eq!(ed.snap_delta(d,0.,98.,0.02,&pauses,0.,false),0.);
    assert!(!ed.magnet.engaged());
    ed.e.banners.push(Banner {t:0.,d:5.,pause:false,..ed.bn_next.clone()});
    ed.magnet = ed.drag_marks(d);
    let delta=ed.snap_delta(d,0.,98.,0.02,&pauses,1.,false);
    drag_banner(&mut ed.e,0,2,4.96+delta,true);
    assert_eq!(ed.snap_guide(d),Some(5.));
}

#[test]
fn export_button_stops_the_job_and_keeps_edits() {
    let mut ed = editor();
    let job=Arc::new(crate::export_progress::Progress::default());
    job.begin(crate::export_progress::Stage::Enhance);
    job.frames(175,600);
    ed.exporting=Some(job.clone());
    let p=w::palette("dark");
    let draw=|ed:&mut EditorUi,ui:&mut Ui| {
        ui.set_width(330.);
        ed.editor_header(ui,&p,true);
    };
    let input=RawInput {screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(516.,600.))),..Default::default()};
    let mut out=ed.ctx.clone().run_ui(input,|ui|draw(&mut ed,ui));
    out.textures_delta.clear();
    let mut stop=None;
    let mut count=false;
    for shape in out.shapes {
        if let egui::epaint::Shape::Text(t)=shape.shape {
            if t.galley.text().contains("Остановить") {stop=Some(t.visual_bounding_rect().center());}
            if t.galley.text().contains("175 из 600") {count=true;}
        }
    }
    assert!(count);
    let pos=stop.expect("видимая кнопка остановки");
    assert!(pos.x<330.);
    frame(&mut ed,vec![Event::PointerMoved(pos),button(pos,true)],draw);
    frame(&mut ed,vec![button(pos,false)],draw);
    assert!(job.cancelled());
    assert_eq!(ed.e.texts[0].text,"Важный момент");
}

#[test]
fn keyboard_delete_only_changes_current_layout() {
    for active in [0,1] {
        let mut ed=editor();
        ed.e.mode="split".into();
        ed.e.default_rects();
        ed.e.layer=None;
        ed.time_sel=None;
        ed.tool=0;
        assert!(ed.e.split_scene(5.));
        ed.e.active=active;
        let keep=ed.e.rects[1-active].name.clone();
        let del=Event::Key{key:Key::Delete,physical_key:None,pressed:true,repeat:false,modifiers:Default::default()};
        frame(&mut ed,vec![del],|_,_|{});
        assert_eq!(ed.e.rects.len(),1);
        assert_eq!(ed.e.rects[0].name,keep);
        assert!(!ed.e.remove_rect());
        ed.sync_scene(4.);
        assert_eq!(ed.e.rects.len(),2);
        ed.sync_scene(5.);
        assert_eq!(ed.e.rects.len(),1);
    }
}

#[test]
fn drag_left_subtitle_time() {
    let mut ed=editor();
    ed.e.subs=vec![subs::Phrase{translation: None, speaker: 0, t0:2.,t1:4.,text:"тест".into()}];
    drag(&mut ed,|ed,ui|{ui.horizontal(|ui|{ed.subtitle_times(ui,&w::palette("dark"),0);});},
         pos2(15.,12.),pos2(45.,12.));
    assert!(ed.e.subs[0].t0>2.);
    assert_eq!(ed.e.subs[0].t1,4.);
}

#[test]
fn move_scene_boundary_on_timeline() {
    let mut ed=editor();
    ed.e.mode="split".into();
    ed.e.default_rects();
    assert!(ed.e.split_scene(5.));
    let y=ed.line_h()-16.;
    drag(&mut ed,|ed,ui|ed.timeline(ui,&w::palette("dark"),516.),pos2(258.,y),pos2(308.,y));
    assert!((ed.e.scenes[1].at-6.).abs()<0.02,"{}",ed.e.scenes[1].at);
    assert!(ed.scene_drag.is_none());
}

#[test]
fn click_scene_then_remove_game_and_merge() {
    let mut ed=editor();
    ed.e.mode="split".into();
    ed.e.default_rects();
    ed.player.pos=5.;
    let ctx=ed.ctx.clone();
    let mut draw=|events:Vec<Event>| {
        let input=RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(342.,500.))),events,..Default::default()};
        let mut output=ctx.run_ui(input,|ui|ed.framing_controls(ui,&w::palette("dark")));
        output.textures_delta.clear();
        output.shapes.into_iter().filter_map(|s|match s.shape{
            egui::Shape::Text(t)=>Some((t.galley.text().to_owned(),t.visual_bounding_rect().center())),
            _=>None,
        }).collect::<Vec<_>>()
    };
    let mut click=|label:&str|{
        let text=draw(vec![]);
        let pos=if label=="Убрать рамку" {
            w::test_button_rect(&ctx,label).expect("видимая кнопка удаления рамки").center()
        } else {
            text.iter().find(|(t,_)|t==label).unwrap_or_else(||panic!("{label} {text:?}")).1
        };
        draw(vec![Event::PointerMoved(pos),button(pos,true)]);
        draw(vec![button(pos,false)]);
    };
    click("Новая сцена");
    click("Игра");
    click("Убрать рамку");
    assert_eq!(ed.e.scenes.len(),2);
    assert_eq!(ed.e.rects.len(),1);
    assert_eq!(ed.e.rects[0].name,"Камера");
    ed.e.merge_scene();
    assert_eq!(ed.e.rects.len(),2);
}

#[test]
fn automatic_regions_share_a_lane_but_delete_separately() {
    let mut ed=editor();
    ed.add_blur([0.1,0.2,0.3,0.4]);
    let h=ed.line_h();
    for i in 0..50 {
        let mut b=ed.e.blurs[0].clone();
        b.auto=true;
        b.review=true;
        b.at=i as f64/6.;
        ed.e.blurs.push(b);
    }
    assert_eq!(ed.line_h(),h+28.);
    let rows=ed.video_rows(Rect::from_min_size(Pos2::ZERO,vec2(512.,ed.line_h())));
    let areas:Vec<_>=rows.iter().filter(|r|r.kind==Lane::Blur).collect();
    assert_eq!(areas.len(),51);
    assert!(areas[..50].iter().all(|r|r.rect==areas[0].rect));
    assert_ne!(areas[0].rect,areas[50].rect);
    ed.select_overlay(Layer::Blur(20));
    frame(&mut ed,vec![],|ed,ui|ed.tool_blurs(ui,&w::palette("dark")));
    ed.delete_selected();
    assert_eq!(ed.e.blurs.len(),50);
    assert!(!ed.e.blurs[0].auto);
}

#[test]
fn preview_magnet_drag() {
    let mut ed = editor();
    ed.e.texts.clear();
    ed.e.layer = None;
    ed.tool = 0;
    ed.time_sel = None;
    ed.e.mode = "split".into();
    ed.e.size = (1920,1080);
    ed.e.default_rects();
    let draw = |ed:&mut EditorUi,ui:&mut Ui| {
        let (r,resp) = ui.allocate_exact_size(vec2(270.,480.),Sense::click_and_drag());
        ed.result_view(ui,&w::palette("dark"),r,&resp);
    };
    let crop = ed.e.rects[0].rect;
    drag(&mut ed,draw,pos2(267.,237.),pos2(132.,117.));
    assert_eq!(ed.e.rects[0].placement,Some([0.25,0.125,0.5]));
    drag(&mut ed,draw,pos2(60.,60.),pos2(60.,177.));
    assert_eq!(ed.e.rects[0].placement,Some([0.25,0.375,0.5]));
    assert_eq!(ed.e.rects[0].rect,crop);
    assert!(ed.e.rects[1].placement.is_none());
    drag(&mut ed,draw,pos2(60.,350.),pos2(60.,300.));
    assert!(ed.e.rects[1].placement.is_some());
    let pos = pos2(65.,150.);
    for _ in 0..2 {
        frame(&mut ed,vec![Event::PointerMoved(pos),button(pos,true)],draw);
        frame(&mut ed,vec![button(pos,false)],draw);
    }
    assert!(ed.e.rects[0].placement.is_none());
    assert!(ed.e.rects[1].placement.is_some());
}
