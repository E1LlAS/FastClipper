use super::*;
use egui::{Context, RawInput};

#[test]
fn glass_interval_and_single_choice_keep_an_explicit_marker_on_both_walls() {
    let ctx = Context::default();
    setup_fonts(&ctx);
    let rail = Rect::from_min_size(pos2(40., 110.), vec2(280., 18.));
    for dark in [false, true] {
        let p = palette(dark);
        apply_style(&ctx, &p);
        for (left, right) in [(-120., 195.), (120., 600.), (66., 69.), (335., 540.)] {
            let kept = Rect::from_min_max(pos2(left, 98.), pos2(right, 158.));
            let mut frame = ctx.run_ui(Default::default(), |ui| {
                for chosen in [true, false] {
                    let (r, resp) = ui.allocate_exact_size(vec2(155., 40.), Sense::click());
                    choice_face(ui, &p, &resp, r, chosen);
                }
                glass_interval(ui.painter(), &p, rail, kept);
            });
            frame.textures_delta.clear();
            let rects: Vec<_> = frame.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) => Some(r),
                _ => None,
            }).collect();
            let cut = rail.intersect(kept);
            let rim = p.text.gamma_multiply(0.82);
            let selected: Vec<_> = rects.iter().filter(|r| r.stroke.color == rim).collect();
            assert_eq!(selected.len(), usize::from(cut.is_positive()));
            if cut.is_positive() {
                assert_eq!(selected[0].rect, cut);
                assert!(selected[0].fill.a() >= 80);
            }
            assert_eq!(rects.iter().filter(|r| r.fill == p.text && r.rect.size() == vec2(26., 2.)).count(), 1);
        }
    }
}

#[test]
fn glass_primary_buttons_keep_contrast_on_both_walls_and_leave_secondary_actions_clear() {
    let ctx = Context::default();
    setup_fonts(&ctx);
    for dark in [true, false] {
        let p = palette(dark);
        apply_style(&ctx, &p);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            button(ui, &p, "Открыть во вкладках", Kind::Accent);
            button(ui, &p, "Склеить", Kind::Soft);
            ui.add_enabled_ui(false, |ui| { button(ui, &p, "Открыть", Kind::Accent); });
        });
        out.textures_delta.clear();
        let filled: Vec<_> = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.stroke.color == p.text.gamma_multiply(0.88) => Some(r.fill),
            _ => None,
        }).collect();
        assert_eq!(filled.len(), 1);
        for surface in room_bounds(dark) {
            for tint in [filled[0], p.text.gamma_multiply(0.62)] {
                assert!(contrast_ratio(surface.blend(tint), p.bg) >= 4.5, "{surface:?} {tint:?}");
            }
        }
    }
}

#[test]
fn glass_contrast_covers_room_and_accent_centres() {
    for dark in [true, false] {
        let p = palette(dark);
        let link = link_ink(&p);
        for surface in room_bounds(dark) {
            for ink in [p.text, p.muted, link] {
                assert!(contrast_ratio(surface, ink) >= 4.5, "{surface:?}/{ink:?}");
            }
            for theme in ["", "529ef4", "000000", "f10200", "ffffff", "f7cf46"] {
                let inherit =
                    palette_with(if dark { "glass_dark" } else { "glass_light" }, theme, "");
                assert!(contrast_ratio(surface, inherit.on_accent) >= 4.5);
            }
        }
    }
}

fn trace(ctx: &Context, p: &Pal) -> (Vec<Rect>, egui::FullOutput) {
    let mut hit = Vec::new();
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(830., 650.))),
        focused: true,
        ..Default::default()
    };
    let out = ctx.run_ui(raw, |ui| {
        hit.clear();
        paint_glass_backdrop(ui.painter(), ui.max_rect(), p);
        hit.push(button(ui, p, "Клипы", Kind::Soft).rect);
        hit.push(button(ui, p, "Готово", Kind::Accent).rect);
        hit.push(button_compact(ui, p, "Настройки", Kind::Soft, true).rect);
        hit.push(tg_button(ui, p, 32.).rect);
        hit.push(ui.fc_button("Меню").rect);
        hit.push(
            egui::ComboBox::from_id_salt("m")
                .selected_text("Пример")
                .show_combo(ui, |ui| {
                    ui.fc_choice(false, "Строка");
                })
                .response
                .rect,
        );
        seg(
            ui,
            p,
            "s",
            &[
                "Сохранение",
                "Эфир",
                "Внешний вид",
                "Нейросети",
                "Программа",
            ],
            &mut 2,
        );
    });
    (hit, out)
}

#[test]
fn one_texture_all_families_no_idle_repaint_and_plain_fallback() {
    let ctx = Context::default();
    setup_fonts(&ctx);
    let mut reference = None;
    for theme in ["glass_dark", "dark", "glass_light"] {
        let mut p = palette_with(theme, "", "");
        p.glass_wall = Wall::Black;
        apply_style(&ctx, &p);
        for _ in 0..6 {
            trace(&ctx, &p).1.textures_delta.clear();
        }
        let (r, mut frame) = trace(&ctx, &p);
        assert_eq!(reference.get_or_insert_with(|| r.clone()), &r);
        if active(&p) {
            let texture = Room::new(&ctx, &p).texture;
            let controls = frame
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    Shape::Callback(c) if c.callback.is::<eframe::egui_glow::CallbackFn>() => {
                        Some(c.rect)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(controls.len(), 8, "wall, six buttons and the selection alone");
            for hit in r {
                assert!(controls.iter().skip(1).any(|c| c.contains_rect(hit)));
            }
            let lens = controls[7];
            let label = |name: &str| frame.shapes.iter().find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == name =>
                    Some(t.galley.rect.translate(t.pos.to_vec2()).center()),
                _ => None,
            }).expect("segment label");
            assert!(lens.contains(label("Внешний вид")));
            assert!(!lens.contains(label("Эфир")));
            assert!(!lens.contains(label("Нейросети")));
            let marks = frame.shapes.iter().filter_map(|s| match &s.shape {
                Shape::Rect(r) if r.fill == p.text && (r.rect.height() - 2.).abs() < 0.1
                    && r.rect.width() >= 12. && lens.contains_rect(r.rect) => Some(r.rect),
                _ => None,
            }).collect::<Vec<_>>();
            assert_eq!(marks.len(), 1, "one readable cue inside the selected lens");
            assert!((marks[0].center().x - lens.center().x).abs() <= 1.);
            assert!(marks[0].top() > label("Внешний вид").y + 6.);
            assert!(
                frame
                    .textures_delta
                    .set
                    .iter()
                    .all(|(id, _)| *id != texture)
            );
            assert!(!ctx.has_requested_repaint());
        } else {
            assert!(
                !frame
                    .shapes
                    .iter()
                    .any(|s| matches!(s.shape, Shape::Callback(_)))
            );
        }
        frame.textures_delta.clear();
    }
}

#[test]
fn working_glass_tones_are_neutral_in_reduced_and_optical_modes() {
    for dark in [true, false] {
        let default = palette(dark);
        assert!(default.glass);
        for wall in [Wall::Black, Wall::White] {
            for a in wall.thumb(dark).pixels {
                assert_eq!(a.r(), a.g());
                assert_eq!(a.g(), a.b());
            }
        }
        for c in [
            default.bg,
            default.card,
            default.field,
            default.side,
            default.soft,
            default.soft_hover,
            default.border,
            default.text,
            default.muted,
            default.accent,
            default.accent_hover,
            default.sel,
            default.on_accent,
        ] {
            assert_eq!(c.r(), c.g());
            assert_eq!(c.g(), c.b());
        }
    }
}
#[test]
fn glass_wall_survives_reload_and_unknown_older_settings_fall_back() {
    for wall in [
        "platinum", "graphite", "wave", "sunset", "white", "black", "silk", "onyx", "tide",
    ] {
        let c = crate::store::Config {
            glass_wallpaper: wall.into(),
            ..Default::default()
        };
        let raw = serde_json::to_string(&c).unwrap();
        let c: crate::store::Config = serde_json::from_str(&raw).unwrap();
        let p = configured("glass_dark", &c);
        assert_eq!(p.glass_wall, Wall::from_key(wall));
        assert_ne!(p.glass_wall, Wall::DefaultWall);
        let sample = p.glass_wall.thumb(true);
        assert!(sample.width() > 0);
    }
    assert_eq!(Wall::from_key("unknown"), Wall::DefaultWall);
    assert_eq!(Wall::DefaultWall.resolved(true), Wall::Onyx);
    assert_eq!(Wall::DefaultWall.resolved(false), Wall::Silk);
}

#[test]
fn lens_alignment_is_continuous_across_ui_clips_and_zoom() {
    let ctx = Context::default();
    let mut p = palette(true);
    p.glass_wall = Wall::Black;
    for size in [vec2(520., 940.), vec2(1890., 700.), vec2(820., 720.)] {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        };
        ctx.run_ui(raw, |ui| {
            let room = Room::new(ui.ctx(), &p);
            let area = ui.ctx().viewport_rect();
            let uv = room.uv(area.center());
            assert!(uv.distance(pos2(0.5, 0.5)) < 0.0001);
            let a = room.uv(area.min);
            let b = room.uv(area.max);
            assert!(a.x >= -0.001 && a.y >= -0.001 && b.x <= 1.001 && b.y <= 1.001);
            for offset in [vec2(0., 0.), vec2(65., 4.), vec2(-9., 36.)] {
                let q = area.center() + offset;
                let uv = room.uv(q);
                assert!(q.distance(room.origin + room.extent * uv.to_vec2()) < 0.002);
            }
        }).textures_delta.clear();
    }
}
#[test]
fn moving_contact_and_release_are_local_and_settle() {
    let ctx = Context::default();
    let p = palette(true);
    let mut hit = Rect::NOTHING;
    let mut first = Optical::default();
    let mut other = first;
    let mut painted = Rect::NOTHING;
    let mut frame = |time: f64, events: Vec<egui::Event>| {
        let raw = RawInput {
            time: Some(time),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(500., 200.))),
            focused: true,
            events,
            ..Default::default()
        };
        ctx.run_ui(raw, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(120., 32.), Sense::click());
            hit = r;
            painted = button_rect(ui, &p, &resp, r);
            first = Optical::read(ui, &resp, painted);
            let (r, resp) = ui.allocate_exact_size(vec2(132., 32.), Sense::click());
            other = Optical::read(ui, &resp, r);
        }).textures_delta.clear();
        (hit, painted, first, other)
    };
    let (r, _, _, _) = frame(0., Vec::new());
    let pos = r.center() + vec2(34., -3.);
    let press = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(0.02, vec![egui::Event::PointerMoved(pos)]);
    let (hit, lift, hover, still) = frame(0.08, Vec::new());
    assert_eq!(hit, r);
    assert!(lift.width() > hit.width() && lift.center().y < hit.center().y);
    assert!(hover.pointer[0] > 0.4 && hover.motion[0] > 0.25);
    assert_eq!(still.motion, Optical::default().motion);
    frame(0.11, vec![press(true)]);
    let (_, down, touch, _) = frame(0.17, Vec::new());
    assert!(down.width() < lift.width() && touch.motion[1] > 0.6 && touch.pointer[2] > 0.4);
    let (_, _, release, _) = frame(0.20, vec![press(false)]);
    assert!(release.motion[2] >= 0.);
    frame(0.23, vec![egui::Event::PointerMoved(pos2(410., 160.))]);
    for i in 1..=35 {
        frame(0.23 + i as f64 / 25., Vec::new());
    }
    let (_, end, stop, _) = frame(1.7, Vec::new());
    assert_eq!(end, r);
    assert_eq!(stop.motion, Optical::default().motion);
    assert!(!ctx.has_requested_repaint());
}

#[test]
fn no_repaint_loop_from_parked_pointer_or_reduced_motion() {
    for reduced in [true, false] {
        let ctx = Context::default();
        let p = palette(true);
        let mut last = None;
        for i in 0..110 {
            let raw = RawInput {
                time: Some(i as f64 * 0.017),
                focused: true,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(500., 200.))),
                // A fresh PointerMoved every frame itself schedules paint in egui.
                // Leave the pointer over the control, then stop sending input.
                events: if i <= 1 { vec![egui::Event::PointerMoved(pos2(48., 21.))] } else { Vec::new() },
                ..Default::default()
            };
            ctx.run_ui(raw, |ui| {
                if reduced {
                    ui.style_mut().animation_time = 0.;
                }
                let (r, resp) = ui.allocate_exact_size(vec2(120., 32.), Sense::click());
                let b = button_rect(ui, &p, &resp, r);
                if reduced {
                    assert_eq!(r, b);
                }
                last = Some(Optical::read(ui, &resp, b));
            }).textures_delta.clear();
        }
        assert_eq!(last.unwrap().motion[0], if reduced { 0. } else { 1. });
        assert!(!ctx.has_requested_repaint(), "idle repaint, reduced={reduced}");
    }
}

#[test]
fn continuous_glass_in_fields_checks_switches_and_group_surfaces() {
    let ctx = Context::default();
    setup_fonts(&ctx);
    let mut baseline = None;
    for name in ["glass_light", "glass_dark", "dark"] {
        let p = palette_with(name, "", "");
        apply_style(&ctx, &p);
        let mut items = Vec::new();
        let mut captured = None;
        for _ in 0..4 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 700.))),
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    items.clear();
                    let mut value = String::new();
                    let mut state = true;
                    items.push(input(ui, &p, &mut value, "Ник или ссылка", 240.).rect);
                    items.push(toggle(ui, &p, &mut state).rect);
                    items.push(check(ui, &p, &mut state, "Выбор").rect);
                    items.push(
                        glass_group(ui, &p, section_frame(&p), |ui| {
                            ui.set_width(390.);
                            ui.set_height(160.);
                            ui.label("Текст");
                        })
                        .response
                        .rect,
                    );
                },
            );
            out.textures_delta.clear();
            captured = Some(out);
        }
        let frame = captured.unwrap();
        let sizes: Vec<_> = items.iter().map(|r| r.size()).collect();
        if let Some(first) = &baseline {
            assert_eq!(first, &sizes, "hit areas changed in {name}");
        } else {
            baseline = Some(sizes);
        }
        let lenses = frame
            .shapes
            .iter()
            .filter(|s| matches!(s.shape, Shape::Callback(_)))
            .count();
        assert_eq!(lenses, if active(&p) { 5 } else { 0 });
    }
}

#[test]
fn foreground_dialog_covers_video_and_keeps_inner_controls_readable() {
    let ctx=egui::Context::default();
    let mut p=palette(true);
    p.glass_wall=Wall::Black;
    for pass in 0..6 {
        let mut out=ctx.run_ui(RawInput {
            time: Some(pass as f64 * 0.21),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO,vec2(720.,500.))),
            ..Default::default()
        },|ui|{
            egui::Modal::new(Id::unique("optical-dialog")).frame(card(&p)).show(ui.ctx(),|ui| {
                ui.label("Текст не перекрывает кадры под окном");
            });
            paint_overlay_surfaces(ui.ctx(),&p);
        });
        let count=out.shapes.iter().filter(|x|matches!(&x.shape,Shape::Callback(_))).count();
        out.textures_delta.clear();
        if pass>3 {assert_eq!(count,1,"dialog not composited on pass {pass}");}
    }
}

#[test]
fn legacy_flat_setting_cannot_disable_the_glass_theme() {
    for theme in ["glass_light", "glass_dark"] {
        let future = serde_json::json!({"glass_opaque":true, "values":[1, null, "future"]});
        let value = serde_json::json!({
            "theme":theme, "glass_opaque":true, "glass_wallpaper":"wave",
            "glass_opaque_v2":false, "future":future
        });
        let cfg: crate::store::Config = serde_json::from_value(value).unwrap();
        let style = crate::w::configured(theme, &cfg);
        assert!(active(&style));
        assert_eq!(style.glass_wall, Wall::Wave);
        assert!(!cfg.rest.contains_key("glass_opaque"));
        let saved = serde_json::to_value(cfg).unwrap();
        assert!(saved.get("glass_opaque").is_none());
        assert_eq!(saved["glass_opaque_v2"], false);
        assert_eq!(saved["future"], future);
    }
}

#[test]
fn glass_scroll_does_not_overlay_wallpaper_and_normal_themes_recover_their_fade() {
    let ctx=egui::Context::default();
    for theme in ["dark","glass_dark","glass_light","light","glass_dark","ny_dark"] {
        let p=crate::w::palette(theme);
        crate::w::apply_style(&ctx,&p);
        let expected=if p.glass {0.}else{egui::style::ScrollFadeStyle::default().strength};
        let mut sample=None;
        ctx.run_ui(Default::default(),|ui|sample=Some(ui.spacing().scroll.fade.strength)).textures_delta.clear();
        assert_eq!(sample,Some(expected),"{theme}");
    }
}

#[test]
fn glass_motion_is_independent_of_theme_and_wallpaper() {
    for (mode, key) in GlassMotion::KEYS.iter().enumerate() {
        let config = crate::store::Config {
            glass_motion: (*key).into(),
            glass_wallpaper: "sunset".into(),
            ..Default::default()
        };
        let persisted = serde_json::to_string(&config).unwrap();
        let loaded: crate::store::Config = serde_json::from_str(&persisted).unwrap();
        for theme in ["glass_dark", "glass_light"] {
            let style = configured(theme, &loaded);
            assert_eq!(style.glass_motion as usize, mode);
            assert_eq!(style.glass_wall, Wall::Sunset);
        }
    }
    for raw in [r#"{}"#, r#"{"glass_motion":"future"}"#] {
        let config: crate::store::Config = serde_json::from_str(raw).unwrap();
        assert_eq!(configured("glass_dark", &config).glass_motion, GlassMotion::Lens);
    }
}
