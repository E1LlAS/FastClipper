use super::*;
use egui::{Context, RawInput};

#[test]
fn lens_refracts_only_the_bevel_in_window_space() {
    let room = Room { texture:TextureId::Managed(22), origin:pos2(-19.,16.),extent:vec2(1152.,768.) };
    for dark in [true,false] {
        let p=palette(dark);
        for (width,height) in [(18.,18.),(40.,22.),(132.,32.),(772.,32.)] {
            for scale in [1.,1.25,1.5,2.] {
                let r=Rect::from_min_size(pos2(40.,31.),vec2(width,height));
                let lens=Lens::soft(r,&p,9.);
                let (a,f)=lens_mesh(room, dark,lens,Light::default(),scale);
                let (b,g)=lens_mesh(room, dark,lens,Light { pointer:Some(pos2(78.,41.)), pressure:1., amount:1., ..Default::default() }, scale);
                assert!(a.is_valid() && f.is_valid());
                assert!(a.vertices.len()<=210);
                assert_eq!(a.texture_id,room.texture);
                for (i,(v,w)) in a.vertices.iter().zip(&b.vertices).enumerate() {
                    assert!(r.expand(1.).contains(v.pos));
                    assert_eq!(v.pos,w.pos);
                    if i>=STEPS*4 {
                        if height >= 24. {
                            for mesh in [&a,&b,&f,&g] {
                                assert_eq!(mesh.vertices[i].color,Color32::TRANSPARENT);
                            }
                        }
                        assert_eq!(v.uv, room.uv(v.pos));
                        assert_eq!(v.uv, w.uv);
                    }
                    if i / STEPS == 2 {
                        let delta=v.uv-room.uv(v.pos);
                        let delta=vec2(delta.x*1152.,delta.y*768.);
                        assert!(delta.length()>=2.);
                        assert_ne!(v.uv,w.uv);
                    }
                }
                assert!(f.vertices.iter().zip(&g.vertices).any(|(a,b)|a.color!=b.color));
            }
        }
    }
}

#[test]
fn glass_contrast_covers_room_and_accent_centres() {
    for dark in [true,false] {
        let p=palette(dark);
        let image=room_image(dark);
        let link=link_ink(&p);
        for bg in image.pixels.iter().step_by(19) {
            for ink in [p.text,p.muted,link] {
                assert!(contrast_ratio(*bg,ink)>=4.5, "{bg:?} / {ink:?}");
            }
        }
        for color in ["","529ef4","bb35a0","1d49a7","fbbc04","ffffff","000000","f10200","f7cf46","c5d95e","777777","00aa8b"] {
            let p=palette_with(if dark {"glass_dark"} else {"glass_light"},color,"");
            for t in 0..=4 {
                let fill=lerp(p.accent,p.accent_hover,t as f32*0.25);
                let ink=legible_ink(p.on_accent,fill);
                let lens=Lens { fill, ink, tint:0.88, ..Lens::soft(Rect::NOTHING,&p,10.) };
                let alpha=lens.face_alpha(dark);
                for bg in image.pixels.iter().step_by(443) {
                    let surface=lerp(*bg,fill,alpha);
                    assert!(contrast_ratio(surface,ink)>=4.5, "{surface:?}, {ink:?} / {color}");
                }
            }
        }
    }
}

fn trace(ctx:&Context,p:&Pal)->(Vec<Rect>,egui::FullOutput) {
    let mut hit=Vec::new();
    let raw=RawInput { screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(830.,650.))),focused:true,..Default::default() };
    let out=ctx.run_ui(raw,|ui|{
        hit.clear();
        paint_glass_backdrop(ui.painter(),ui.max_rect(),p);
        hit.push(button(ui,p,"Клипы",Kind::Soft).rect);
        hit.push(button(ui,p,"Готово",Kind::Accent).rect);
        hit.push(button_compact(ui,p,"Настройки",Kind::Soft,true).rect);
        hit.push(tg_button(ui,p,32.).rect);
        hit.push(ui.fc_button("Меню").rect);
        hit.push(egui::ComboBox::from_id_salt("m").selected_text("Пример").show_combo(ui,|ui|{ui.fc_choice(false,"Строка");}).response.rect);
        seg(ui,p,"s",&["Сохранение","Эфир","Внешний вид","Нейросети","Программа"],&mut 2);
    });
    (hit,out)
}

#[test]
fn one_texture_all_families_no_idle_repaint_solid_and_plain_fallback() {
    let ctx=Context::default();
    setup_fonts(&ctx);
    let mut reference=None;
    for (theme,solid) in [("glass_dark",false),("glass_dark",true),("dark",false),("glass_light",false)] {
        let mut p=palette_with(theme,"","");
        p.glass_opaque=solid;
        apply_style(&ctx,&p);
        for _ in 0..6 {trace(&ctx,&p).1.textures_delta.clear();}
        let (r,mut frame)=trace(&ctx,&p);
        assert_eq!(reference.get_or_insert_with(|| r.clone()),&r);
        if active(&p) {
            let texture=Room::new(&ctx,p.dark).texture;
            let faces=frame.shapes.iter().filter(|s|matches!(&s.shape,Shape::Vec(v) if v.iter().any(|e|matches!(e,Shape::Mesh(m) if m.texture_id==texture)))).count();
            assert_eq!(faces,8,"six resting surfaces, a shared rail and one selection");
            // Full-size and compact secondary actions both get a clear lens at rest.
            for index in [0,2] {
                assert!(frame.shapes.iter().any(|s| matches!(&s.shape,Shape::Vec(v)
                    if v.iter().any(|e|matches!(e,Shape::Mesh(m)
                        if m.texture_id==texture && m.calc_bounds().contains(r[index].center()))))));
            }
            let y=r.last().unwrap().bottom();
            let mut parts: Vec<_> = frame.shapes.iter().filter_map(|s| match &s.shape {
                Shape::Vec(shapes) => shapes.iter().find_map(|s| match s {
                    Shape::Mesh(m) if m.texture_id == texture && m.calc_bounds().top() > y => Some(m.calc_bounds()),
                    _ => None,
                }),
                _ => None,
            }).collect();
            assert_eq!(parts.len(),2);
            parts.sort_by(|a,b| b.width().total_cmp(&a.width()));
            assert!(parts[0].contains_rect(parts[1]));
            assert!(frame.textures_delta.set.iter().all(|(id,_)|*id!=texture));
            assert!(!ctx.has_requested_repaint());
        } else {
            assert!(!frame.shapes.iter().any(|s|matches!(&s.shape,Shape::Vec(v) if v.iter().any(|e|matches!(e,Shape::Mesh(m) if m.texture_id!=TextureId::default())))));
        }
        frame.textures_delta.clear();
    }
}

#[test]
fn working_glass_tones_are_neutral_in_reduced_and_optical_modes() {
    for dark in [true,false] {
        let default=palette(dark);
        assert!(default.glass);
        let clamp=room_bounds(dark);
        for a in room_image(dark).pixels {
            assert_eq!(a.r(),a.g());
            assert_eq!(a.g(),a.b());
            assert!((clamp[0].r()..=clamp[1].r()).contains(&a.r()));
        }
        for c in [default.bg,default.card,default.field,default.side,default.soft,default.soft_hover,
                  default.border,default.text,default.muted,default.accent,default.accent_hover,default.sel,default.on_accent] {
            assert_eq!(c.r(),c.g());
            assert_eq!(c.g(),c.b());
        }
    }
}


#[test]
fn moving_prism_is_finite_local_directional_and_has_distinct_uvs() {
    let state = |dir| Motion::sample(dir, 1. / 60., 2.).unwrap();
    assert!(Motion::sample(vec2(0.1, 0.), 1. / 60., 2.).is_none());
    let right = state(vec2(15., 0.));
    let left = state(vec2(-15., 0.));
    let early = right.at_time(2.04).unwrap();
    assert!(early.strength < right.strength && early.strength > 0.25);
    assert!(right.at_time(2.12).is_none());
    let room = Room { texture:TextureId::Managed(22), origin:pos2(-19.,16.),extent:vec2(1152.,768.) };
    for dark in [false, true] {
        let r = Rect::from_min_size(pos2(40., 31.), vec2(132., 32.));
        let lens = Lens::soft(r, &palette(dark), 9.);
        let stationary = Light { pointer: Some(pos2(102., 39.)), amount: 1., ..Default::default() };
        assert!(prism_meshes(room, dark, lens, stationary).is_none());
        let (a, af) = prism_meshes(room, dark, lens, Light { motion: Some(right), ..stationary }).unwrap();
        let (b, bf) = prism_meshes(room, dark, lens, Light { motion: Some(left), ..stationary }).unwrap();
        assert!(a.is_valid() && af.is_valid() && b.is_valid() && bf.is_valid());
        assert_eq!(a.texture_id, room.texture);
        assert!(a.vertices.iter().all(|v| r.shrink(0.5).contains(v.pos)));
        assert!(af.vertices.iter().filter(|v| v.color.a() > 0).all(|v| v.pos.distance(stationary.pointer.unwrap()) < 25.));
        assert!(a.vertices.iter().zip(&b.vertices).any(|(x,y)| x.uv.distance(y.uv) > 0.0005 && x.color.a() > 0 && y.color.a() > 0));
        assert!(af.vertices.iter().zip(&bf.vertices).any(|(x,y)| x.color != y.color));
        assert!(af.vertices.iter().any(|v| v.color.r().abs_diff(v.color.b()) > 2));
        let (base1, paint1) = lens_mesh(room, dark, lens, stationary, 1.);
        let (base2, paint2) = lens_mesh(room, dark, lens, Light { motion: Some(right), ..stationary }, 1.);
        assert_eq!(base1.vertices, base2.vertices);
        assert_eq!(paint1.vertices, paint2.vertices);
    }
}

#[test]
fn raw_pointer_motion_does_not_colour_neighbors_parked_or_calm_faces() {
    let ctx = Context::default();
    setup_fonts(&ctx);
    let r = Rect::from_min_size(pos2(30., 21.), vec2(130., 35.));
    let other = r.translate(vec2(134., 0.));
    let frame = |time, position: Option<Pos2>| {
        let mut hit = [Light::default(); 2];
        let input = egui::RawInput {
            time: Some(time),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO,vec2(400.,150.))),
            focused: true,
            events: position.into_iter().map(egui::Event::PointerMoved).collect(),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            hit = [r, other].map(|area| {
                let resp = ui.interact(area, Id::unique(("glass-prism-input", area.min.x.to_bits())), Sense::click());
                Light::for_response(ui, &resp)
            });
        }).textures_delta.clear();
        hit
    };
    frame(0., Some(pos2(78., 37.)));
    frame(0.04, None);
    frame(0.19, None);
    let active = frame(0.205, Some(pos2(96., 37.)));
    assert!(active[0].motion.is_some() && active[1].motion.is_none());
    let still = frame(0.36, None);
    assert!(still[0].pointer.is_some() && still[0].motion.is_none());
    assert!(frame(0.39, Some(pos2(216., 37.)))[0].motion.is_none());
    let mut config = crate::store::Config::default();
    config.logo_calm = true;
    ui_icons::Skin::from_cfg(&config).store(&ctx);
    let calm = frame(0.42, Some(pos2(235., 37.)));
    assert!(calm[1].motion.is_none() && calm[1].pointer.is_none());
}

#[test]
fn glass_reflection_tracks_pointer_and_preserves_label_surface() {
    for dark in [false,true] {
        let p=palette(dark);
        let room=Room{texture:TextureId::Managed(8),origin:Pos2::ZERO,extent:vec2(1400.,800.)};
        let r=Rect::from_min_size(Pos2::ZERO,vec2(124.,32.));
        let sample=|x|lens_mesh(room,dark,Lens::soft(r,&p,16.),Light{
            pointer:Some(pos2(x,16.)),amount:1.,..Default::default()
        },1.).1;
        let a=sample(26.);
        let b=sample(92.);
        let rim=&a.vertices[STEPS..2*STEPS];
        assert!(rim.iter().all(|v|v.color.r()==v.color.b() && v.color.g()==v.color.r()));
        assert_ne!(rim,&b.vertices[STEPS..2*STEPS]);
        assert_eq!(&a.vertices[4*STEPS..],&b.vertices[4*STEPS..]);
        assert!(contrast_ratio(p.text,p.sel)>=4.5);
    }
}

#[test]
fn continuous_glass_in_fields_checks_switches_and_group_surfaces() {
    let ctx=Context::default();
    setup_fonts(&ctx);
    let mut baseline=None;
    for (name,solid) in [("glass_light",false),("glass_dark",false),("glass_dark",true),("dark",false)]{
        let mut p=palette_with(name,"","");
        p.glass_opaque=solid;
        apply_style(&ctx,&p);
        let mut items=Vec::new();
        let mut captured=None;
        for _ in 0..4 {
            let mut out=ctx.run_ui(RawInput{
                screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(840.,700.))),
                focused:true,..Default::default()
            },|ui|{
                items.clear();
                let mut value=String::new();
                let mut state=true;
                items.push(input(ui,&p,&mut value,"Ник или ссылка",240.).rect);
                items.push(toggle(ui,&p,&mut state).rect);
                items.push(check(ui,&p,&mut state,"Выбор").rect);
                items.push(glass_group(ui,&p,section_frame(&p),|ui|{
                    ui.set_width(390.);
                    ui.set_height(160.);
                    ui.label("Текст");
                }).response.rect);
            });
            out.textures_delta.clear();
            captured=Some(out);
        }
        let frame=captured.unwrap();
        let sizes:Vec<_>=items.iter().map(|r|r.size()).collect();
        if let Some(first)=&baseline {
            assert_eq!(first,&sizes,"hit areas changed in {name}, solid={solid}");
        }else{baseline=Some(sizes);}
        let lenses=frame.shapes.iter().filter(|s|matches!(&s.shape,Shape::Vec(v)
            if v.iter().any(|e|matches!(e,Shape::Mesh(m) if m.texture_id!=TextureId::default())))).count();
        assert_eq!(lenses,if active(&p){4}else{0});
    }
}
