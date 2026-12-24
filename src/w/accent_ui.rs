//! Named accent palettes and a keyboard-editable custom color.
use super::*;

#[derive(Clone, Copy)]
struct Chip {
    fill: Color32,
    ink: Color32,
}

impl Chip {
    fn native(p: &Pal, ink: Color32) -> Self {
        Self { fill: p.bg, ink }
    }
}

struct Preset {
    id: &'static str,
    name: &'static str,
    dark: &'static str,
    light: &'static str,
    legacy: &'static str,
}

// Display names can change without altering persisted IDs or colors.
// Light keeps the dark hues except for the monochrome inverse.
// legacy is the fallback HEX stored by the earlier FastClipper accent menu.
const PRESETS: [Preset; 8] = [
    Preset { id: "azure", name: "Лазурь", dark: "529ef4", light: "529ef4", legacy: "489df4" },
    Preset { id: "fuchsia", name: "Фуксия", dark: "bb35a0", light: "bb35a0", legacy: "d75aa8" },
    Preset { id: "indigo", name: "Кобальт", dark: "1d49a7", light: "1d49a7", legacy: "758cff" },
    Preset { id: "spectrum", name: "Янтарь", dark: "fbbc04", light: "fbbc04", legacy: "ffc43d" },
    Preset { id: "mono", name: "Монохром", dark: "ffffff", light: "000000", legacy: "f0f1f5" },
    Preset { id: "scarlet", name: "Алый", dark: "f10200", light: "f10200", legacy: "ff5e65" },
    Preset { id: "honey", name: "Мёд", dark: "f7cf46", light: "f7cf46", legacy: "e7d279" },
    Preset { id: "lime", name: "Лайм", dark: "c5d95e", light: "c5d95e", legacy: "c2d96d" },
];

fn preset_chip(p: &Pal, preset: &Preset) -> Chip {
    Chip::native(p, parse_hex(if p.dark { preset.dark } else { preset.light }).unwrap_or(p.accent))
}

fn selected(cfg: &crate::store::Config) -> Option<&'static Preset> {
    // Older versions only know the stored hex. If such a version changes it,
    // a stale preset identifier must not silently overwrite the new color.
    PRESETS.iter().find(|x| x.id == cfg.accent_preset
        && (cfg.accent.eq_ignore_ascii_case(x.dark) || cfg.accent.eq_ignore_ascii_case(x.legacy)))
}

pub(super) fn has_named_preset(cfg: &crate::store::Config) -> bool {
    selected(cfg).is_some()
}

/// The saved HEX and preset stay in the profile while the theme owns the tint.
pub(crate) fn locked(theme: &str) -> bool {
    matches!(theme, "glass_dark" | "glass_light")
}

pub(crate) fn effective_hex<'a>(theme: &str, cfg: &'a crate::store::Config) -> std::borrow::Cow<'a, str> {
    if locked(theme) { return std::borrow::Cow::Borrowed(""); }
    std::borrow::Cow::Borrowed(selected(cfg).map_or(cfg.accent.as_str(), |preset| tone(theme, preset)))
}

fn tone(theme: &str, preset: &Preset) -> &'static str {
    if palette(theme).dark { preset.dark } else { preset.light }
}

fn save_preset(cfg: &mut crate::store::Config, preset: Option<&Preset>) {
    cfg.set_color(0, preset.map_or("", |x| x.dark).to_string());
    if let Some(preset) = preset { cfg.accent_preset = preset.id.to_string(); }
}

fn chip(sample: Chip) -> egui::Atom<'static> {
    egui::Atom::paint(vec2(29., 24.), move |ui, args| {
        let r = Rect::from_center_size(args.rect.center(), vec2(23., 23.));
        let pnt = ui.painter();
        pnt.rect_filled(r, 7, sample.fill);
        // Keep the sampled ink exact even when it nearly matches the theme.
        if contrast_ratio(sample.fill, sample.ink) < 2.5 {
            let edge = legible_ink(Color32::WHITE, sample.fill).gamma_multiply(0.65);
            let px = 1. / pnt.pixels_per_point();
            for offset in [vec2(px,0.),vec2(-px,0.),vec2(0.,px),vec2(0.,-px)] {
                pnt.text(r.center()+offset, Align2::CENTER_CENTER, "Aa", fb(11.5), edge);
            }
        }
        pnt.text(r.center(), Align2::CENTER_CENTER, "Aa", fb(11.5), sample.ink);
    })
}

fn choice(ui: &mut Ui, p: &Pal, name: &str, sample: Chip, current: bool) -> bool {
    let mut button = egui::Button::selectable(current, (chip(sample), name))
        .min_size(vec2(ui.available_width(), 30.));
    if current {
        let ink=p.text;
        button = button.fill(p.soft_hover).stroke(Stroke::new(1.,p.muted))
            .right_text(egui::Atom::paint(vec2(13.,13.), move |ui,args|{
            let c=args.rect.center();
            let stroke=Stroke::new(1.6,ink);
            ui.painter().line_segment([c+vec2(-4.,0.),c+vec2(-1.,3.)],stroke);
            ui.painter().line_segment([c+vec2(-1.,3.),c+vec2(4.,-3.)],stroke);
        }));
    }
    let resp = if current {
        // Keep this native click/keyboard target. Freeze only the hover
        // skin, not its selected surface, marker, focus or position.
        ui.scope(|ui| {
            let widgets=&mut ui.visuals_mut().widgets;
            widgets.hovered=widgets.inactive;
            ui.fc_add(true, button, true)
        }).inner
    } else {
        // Use the same ID scope whether this row becomes selected or not.
        ui.scope(|ui| ui.fc_add(true, button, false)).inner.on_hover_text(name)
    };
    resp.widget_info(||egui::WidgetInfo::selected(egui::Role::RadioButton, resp.enabled(), current, name));
    if resp.has_focus() {
        ui.painter().rect_stroke(resp.rect.shrink(1.), 6, Stroke::new(1.5, p.text), StrokeKind::Inside);
    }
    resp.clicked()
}

#[derive(Clone)]
struct Draft { color: Color32, hex: String, focus_hex: bool }
impl Draft {
    fn new(color: Color32) -> Self {
        Self { color, hex: format!("#{}",to_hex(color).to_ascii_uppercase()), focus_hex:true }
    }
}

fn custom_modal(ui: &mut Ui, p: &Pal, theme: &str, draft: &mut Draft) -> (bool, bool) {
    let mut apply = false;
    let mut cancel = false;
    let result = egui::Modal::new(Id::unique("accent_custom_modal"))
        .backdrop_color(backdrop(p)).frame(card(p).inner_margin(18)).show(ui.ctx(), |ui| {
        let width=(ui.ctx().content_rect().width()-72.).clamp(210.,354.);
        ui.set_width(width);
        title(ui,p,"Свой цвет акцента",T_TITLE);
        wrap(ui,p,"Выбери оттенок в палитре или введи шестизначный HEX.",T_HINT,true);
        ui.horizontal_wrapped(|ui|{
            let picker=egui::color_picker::color_edit_button_srgba(ui,&mut draft.color,egui::color_picker::Alpha::Opaque);
            picker.widget_info(||egui::WidgetInfo::labeled(egui::Role::Button,picker.enabled(),"Открыть палитру акцента"));
            if picker.changed() {
                draft.hex=format!("#{}",to_hex(draft.color).to_ascii_uppercase());
            }
            let hex=super::edit_field(ui,p,true,egui::TextEdit::singleline(&mut draft.hex)
                .id_salt("accent_custom_hex").desired_width(112.)
                .hint_text("#9146FF").font(FontId::monospace(14.)));
            hex.widget_info(||egui::WidgetInfo::labeled(egui::Role::TextInput,hex.enabled(),"HEX цвета акцента"));
            if std::mem::take(&mut draft.focus_hex) { hex.request_focus(); }
            if hex.changed() && let Some(color)=parse_hex(&draft.hex) { draft.color = color; }
        });
        let invalid = parse_hex(&draft.hex).is_none();
        let preview=palette_with(theme,&to_hex(draft.color),"");
        let (r,_)=ui.allocate_exact_size(vec2(width,CTL_H),Sense::hover());
        ui.painter().rect_filled(r,8,preview.accent);
        ui.painter().text(r.center(),Align2::CENTER_CENTER,"Aa · Образец",fb(T_TEXT),preview.on_accent);
        if invalid { wrap(ui,p,"Нужен код из шести букв A–F и цифр, например #9146FF.",T_HINT,false); }
        ui.horizontal_wrapped(|ui| {
            cancel = button(ui,p,"Отмена",Kind::Soft).clicked();
            apply = feature_button(ui,p,"Применить",Kind::Accent,invalid.then_some("Введи действительный HEX.")).clicked();
        });
    });
    (apply,cancel || result.should_close())
}

const FIXED_HINT: &str = "В Liquid Glass цвет акцента задаёт тема.";

/// Use disabled native semantics and a different popup ID, not an overlay.
/// The previous picker cannot reopen via focus, Enter or stale modal state.
pub(crate) fn fixed_controls(ui: &mut Ui, p: &Pal) -> (Response, Response) {
    let controls = ui.horizontal_wrapped(|ui| {
        form_label(ui, p, "Цвет акцента", 140., false);
        ui.add_enabled_ui(false, |ui| {
            let picker = egui::ComboBox::from_id_salt("glass_fixed_tint")
                .selected_text((chip(Chip::native(p,p.accent)), "Цвет темы"))
                .width(225.).wrap_mode(egui::TextWrapMode::Truncate)
                .show_combo(ui, |_| ()).response.on_disabled_hover_text(FIXED_HINT);
            picker.widget_info(|| egui::WidgetInfo::labeled(
                egui::Role::ComboBox, false, "Цвет акцента: цвет темы"));
            let custom = button(ui, p, "Свой цвет…", Kind::Soft).on_disabled_hover_text(FIXED_HINT);
            (picker, custom)
        }).inner
    }).inner;
    wrap(ui, p, FIXED_HINT, T_HINT, true);
    controls
}

pub(crate) fn settings(ui: &mut Ui, p: &Pal, theme: &str, cfg: &mut crate::store::Config) -> bool {
    let id=ui.make_persistent_id("appearance_accent_custom");
    if locked(theme) {
        ui.ctx().data_mut(|d| d.remove::<Draft>(id));
        wrap(ui,p,FIXED_HINT,T_HINT,true);
        return false;
    }
    let mut draft=ui.ctx().data(|d|d.get_temp::<Draft>(id));
    let current=selected(cfg);
    let native=cfg.accent.is_empty();
    let effective=configured(theme,cfg);
    let shown_chip=current.map_or_else(|| Chip::native(p,effective.accent), |v| preset_chip(p,v));
    let name=current.map_or_else(|| if native {"Цвет темы".into()} else {format!("Свой цвет #{}",cfg.accent.to_ascii_uppercase())}, |v| v.name.to_owned());
    let mut pick=None;
    let mut custom_trigger=None;
    ui.horizontal_wrapped(|ui| {
        form_label(ui,p,"Цвет акцента",140.,false);
        let was_open_id=ui.make_persistent_id("appearance_accent_menu_open");
        let was_open=ui.ctx().data(|d| d.get_temp::<bool>(was_open_id)).unwrap_or(false);
        let shown=ui.scope(|ui|{
            // Eguis native focused/open style normally fills with the global accent.
            // Keep the label surface neutral at all times: palette chips still show
            // the accent, but bright accents cannot wash out the selected name.
            let v=ui.visuals_mut();
            let option_hover=v.widgets.hovered;
            v.widgets.hovered=v.widgets.inactive;
            v.widgets.active.bg_fill=p.soft_hover;
            v.widgets.active.weak_bg_fill=p.soft_hover;
            v.widgets.open.bg_fill=p.soft_hover;
            v.widgets.open.weak_bg_fill=p.soft_hover;
            v.widgets.active.bg_stroke=Stroke::new(1.,p.muted);
            v.widgets.open.bg_stroke=Stroke::new(1.,p.muted);
            v.selection.bg_fill=p.soft_hover;
            v.selection.stroke=Stroke::new(1.,p.text);
            egui::ComboBox::from_id_salt("appearance_accent_presets")
            .selected_text((chip(shown_chip),name.as_str()))
            .width(225.).height(385.).wrap_mode(egui::TextWrapMode::Truncate)
            .show_combo(ui,|ui|{
                // The closed trigger is the current swatch. Unselected
                // options in the popup still get their ordinary response.
                ui.visuals_mut().widgets.hovered=option_hover;
                if choice(ui,p,"Цвет темы", Chip::native(p,palette(theme).accent),native) { pick=Some(None); }
                for v in &PRESETS {
                    if choice(ui,p,v.name,preset_chip(p,v),current.is_some_and(|x|x.id==v.id)){
                        pick=Some(Some(v));
                    }
                }
            })
        }).inner;
        let open=shown.inner.is_some();
        let combo=shown.response;
        ui.ctx().data_mut(|d| d.insert_temp(was_open_id,open));
        combo.widget_info(||egui::WidgetInfo::labeled(egui::Role::ComboBox,combo.enabled(),format!("Цвет акцента: {name}")));
        if combo.has_focus(){
            ui.painter().rect_stroke(combo.rect.shrink(1.),6,Stroke::new(1.5,p.text),StrokeKind::Inside);
        }
        if pick.is_some() || (was_open && !open && ui.input(|i|i.key_pressed(egui::Key::Escape))) {
            combo.request_focus();
        }
        let custom=button(ui,p,"Свой цвет…",Kind::Soft)
            .on_hover_text("Открыть палитру и поле HEX.");
        if custom.clicked() { draft=Some(Draft::new(parse_hex(&effective_hex(theme,cfg)).unwrap_or(effective.accent))); }
        custom_trigger=Some(custom);
    });
    wrap(ui,p,"Задаёт цвет кнопок, значков, ссылок и выделения. Тема и компоновка не меняются.",T_HINT,true);
    let mut changed=false;
    if let Some(preset)=pick {
        save_preset(cfg,preset);
        changed=true;
    }
    if let Some(d) = &mut draft {
        let (apply,close)=custom_modal(ui,p,theme,d);
        if apply {
            cfg.set_color(0,to_hex(d.color));
            changed=true;
        }
        if apply || close {
            draft=None;
            if let Some(trigger)=custom_trigger{trigger.request_focus();}
        }
    }
    ui.ctx().data_mut(|d| if let Some(draft)=draft {d.insert_temp(id,draft);} else {d.remove::<Draft>(id);});
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_names_keep_persisted_ids_and_active_colors() {
        let expected = [
            ("azure", "Лазурь", 0x529ef4, "489df4"),
            ("fuchsia", "Фуксия", 0xbb35a0, "d75aa8"),
            ("indigo", "Кобальт", 0x1d49a7, "758cff"),
            ("spectrum", "Янтарь", 0xfbbc04, "ffc43d"),
            ("mono", "Монохром", 0xffffff, "f0f1f5"),
            ("scarlet", "Алый", 0xf10200, "ff5e65"),
            ("honey", "Мёд", 0xf7cf46, "e7d279"),
            ("lime", "Лайм", 0xc5d95e, "c2d96d"),
        ];
        for (preset, (id, name, rgb, legacy)) in PRESETS.iter().zip(expected) {
            assert_eq!((preset.id, preset.name, preset.legacy), (id, name, legacy));
            let old_json=serde_json::json!({"accent_preset":preset.id,"accent":preset.legacy});
            let mut cfg:crate::store::Config=serde_json::from_value(old_json).unwrap();
            assert!(selected(&cfg).is_some(),"old preset lost: {name}");
            for theme in ["dark","oled"] {
                assert_eq!(configured(theme,&cfg).accent,hex(rgb),"{name} {theme}");
            }
            save_preset(&mut cfg,Some(preset));
            assert_eq!(cfg.accent,preset.dark);
            assert_eq!(configured("light",&cfg).accent,hex(if preset.id=="mono" {0} else {rgb}));
        }
    }

    #[test]
    fn glass_masks_presets_custom_hex_and_icon_family_without_erasing_them() {
        for (id, accent) in [("scarlet","f10200"),("azure","489df4"),("","15aa86")] {
            let mut cfg=crate::store::Config {
                theme:"dark".into(), accent:accent.into(), accent_preset:id.into(),
                ui_layout:"timeline".into(), ..Default::default()
            };
            let saved=configured("dark",&cfg);
            let icons=ui_icons::Skin::from_cfg(&cfg);
            for theme in ["glass_light","glass_dark"] {
                cfg.theme=theme.into();
                for solid in [false,true] {
                    cfg.glass_opaque=solid;
                    let before=serde_json::to_string(&cfg).unwrap();
                    let g=configured(theme,&cfg);
                    let stock=palette(theme);
                    assert_eq!([g.accent,g.accent_hover,g.on_accent,g.sel,g.logo,link_ink(&g)],
                               [stock.accent,stock.accent_hover,stock.on_accent,stock.sel,stock.accent,link_ink(&Pal{glass_opaque:solid,..stock})]);
                    assert_eq!(g.logo_eyes,stock.on_accent);
                    assert!(ui_icons::Skin::from_cfg(&cfg)==ui_icons::Skin::default());
                    assert_eq!(effective_hex(theme,&cfg),"");
                    assert_eq!(before,serde_json::to_string(&cfg).unwrap());
                    cfg.logo_color="48c69d".into();
                    assert_eq!(configured(theme,&cfg).logo,hex(0x48c69d));
                    cfg.logo_color.clear();
                }
            }
            cfg.theme="dark".into();
            assert_eq!((&*cfg.accent_preset,&*cfg.accent,&*cfg.ui_layout),(id,accent,"timeline"));
            assert_eq!(configured("dark",&cfg).accent,saved.accent);
            assert!(ui_icons::Skin::from_cfg(&cfg)==icons);
        }
    }

    #[test]
    fn fixed_controls_ignore_pointer_and_tab_reaches_the_next_control() {
        use egui::{Event, Key, RawInput, PointerButton};
        for theme in ["glass_light","glass_dark"] {
            for solid in [false,true] {
                let ctx=egui::Context::default();
                setup_fonts(&ctx);
                let p=Pal{glass_opaque:solid,..palette(theme)};
                apply_style(&ctx,&p);
                let mut positions=[egui::Pos2::ZERO;2];
                let mut next=false;
                let frame=|events:Vec<Event>, positions:&mut [egui::Pos2;2], next:&mut bool| {
                    ctx.run_ui(RawInput {events,focused:true,..Default::default()},|ui|{
                        let (combo, custom)=fixed_controls(ui,&p);
                        *positions=[combo.rect.center(),custom.rect.center()];
                        for r in [combo,custom] {
                            assert!(!r.enabled() && !r.has_focus() && !r.clicked());
                        }
                        let mut on=false;
                        *next=check(ui,&p,&mut on,"Далее").has_focus();
                    }).textures_delta.clear();
                };
                frame(vec![],&mut positions,&mut next);
                for pos in positions {
                    for pressed in [true,false] {
                        frame(vec![Event::PointerMoved(pos), Event::PointerButton {
                            pos,button:PointerButton::Primary,pressed,modifiers:Default::default()
                        }],&mut positions,&mut next);
                    }
                }
                frame(vec![Event::PointerGone,Event::Key{key:Key::Tab,physical_key:None,
                    pressed:true, repeat:false, modifiers:Default::default()}], &mut positions,&mut next);
                frame(vec![],&mut positions,&mut next);
                assert!(next,"Tab must skip locked controls");
            }
        }
    }

    #[test]
    fn current_swatch_paints_identically_after_pointer_enter_and_leave() {
        use egui::{Event,RawInput};
        for theme in ["dark","light"] {
            let ctx=egui::Context::default();
            setup_fonts(&ctx);
            let mut cfg=crate::store::Config{theme:theme.into(),..Default::default()};
            save_preset(&mut cfg,Some(&PRESETS[0]));
            let p=configured(theme,&cfg);
            apply_style(&ctx,&p);
            let bound=Rect::from_min_size(egui::Pos2::ZERO,vec2(330.,120.));
            let frame=|events|{
                let mut out=ctx.run_ui(RawInput{screen_rect:Some(bound),events,..Default::default()},|ui|{
                    choice(ui,&p,PRESETS[0].name,preset_chip(&p,&PRESETS[0]),true);
                    choice(ui,&p,PRESETS[1].name,preset_chip(&p,&PRESETS[1]),false);
                });
                out.textures_delta.clear();
                out
            };
            frame(vec![]);
            let baseline=frame(vec![]);
            let shape_keys=|all:&egui::FullOutput| all.shapes.iter().filter(|s|s.shape.visual_bounding_rect().bottom()<=32.)
                .map(|s|format!("{:?}",s.shape)).collect::<Vec<_>>();
            let idle=shape_keys(&baseline);
            assert!(!idle.is_empty());
            frame(vec![Event::PointerMoved(pos2(24.,14.))]);
            let hover=frame(vec![]);
            assert_eq!(shape_keys(&hover),idle,"{theme}: selected chip moved or changed appearance on hover");
            let leave=frame(vec![Event::PointerGone]);
            assert_eq!(shape_keys(&leave),idle,"{theme}: selected chip moved on leave");
        }
    }

    #[test]
    fn old_hex_and_native_default_are_untouched() {
        let old: crate::store::Config = serde_json::from_str(r#"{"accent":"20577c","logo_color":"33ab77","ui_layout":"timeline"}"#).unwrap();
        assert_eq!(effective_hex("dark",&old),"20577c");
        assert_eq!(old.ui_layout,"classic");
        assert_eq!(configured("dark",&old).logo,hex(0x33ab77));
        let native=crate::store::Config::default();
        for theme in ["dark","light","oled","glass_dark","glass_light"] {
            assert_eq!(configured(theme,&native).accent,palette(theme).accent);
        }
    }

    #[test]
    fn fastik_eyes_follow_only_inherited_named_accents() {
        let mut cfg = crate::store::Config::default();
        for preset in &PRESETS {
            save_preset(&mut cfg, Some(preset));
            for theme in ["dark", "light", "oled", "glass_dark", "glass_light"] {
                let p = configured(theme, &cfg);
                assert_eq!(p.logo, p.accent);
                assert!(contrast_ratio(p.logo, p.logo_eyes) >= 4.5, "{} {theme}", preset.id);
            }
        }

        save_preset(&mut cfg, PRESETS.iter().find(|x| x.id == "mono"));
        let inherited = configured("dark", &cfg);
        assert!(contrast_ratio(inherited.logo, inherited.logo_eyes) >= 10.);
        let festive = configured("ny_dark", &cfg);
        assert_eq!(festive.logo, palette("ny_dark").logo);
        assert_eq!(festive.logo_eyes, Color32::WHITE);

        cfg.logo_color = to_hex(inherited.logo); // Even when the explicit color matches.
        cfg.helper_color = "ffd34d".to_owned();
        cfg.helper_eyes = 2;
        let explicit = configured("dark", &cfg);
        assert_eq!(explicit.logo, inherited.logo);
        assert_eq!(explicit.logo_eyes, Color32::WHITE);
        assert_eq!(explicit.helper.eyes, Color32::WHITE);
        assert_eq!(explicit.helper.body, crate::logo::HELPER_YELLOW);
        cfg.logo_color.clear();
        assert_eq!(configured("dark", &cfg).helper.eyes, explicit.helper.eyes);

        cfg.accent_preset.clear(); // The same old, user-entered HEX is not a named preset.
        assert_eq!(configured("dark", &cfg).logo_eyes, Color32::WHITE);
        cfg.accent_preset = "azure".to_owned(); // Mismatched legacy metadata.
        assert_eq!(configured("dark", &cfg).logo_eyes, Color32::WHITE);
        save_preset(&mut cfg, None);
        assert_eq!(configured("dark", &cfg).logo_eyes, Color32::WHITE);
    }

    #[test]
    fn all_eight_persist_independently_and_keep_readable_text() {
        let mut cfg=crate::store::Config::default();
        cfg.ui_layout="timeline".into();
        cfg.theme="glass_dark".into();
        cfg.logo_color="33ab77".into();
        for preset in &PRESETS {
            save_preset(&mut cfg,Some(preset));
            let clone: crate::store::Config=serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
            assert_eq!(selected(&clone).unwrap().id,preset.id);
            assert_eq!(clone.ui_layout,"classic");
            assert_eq!(clone.theme,"glass_dark");
            assert_eq!(clone.logo_color,"33ab77");
            for theme in ["dark","light","oled","glass_dark","glass_light"] {
                let p=configured(theme,&clone);
                assert!(contrast_ratio(p.accent,p.on_accent)>=4.5,"{} {theme}",preset.id);
                assert!(contrast_ratio(p.accent_hover,p.on_accent)>=4.5,"{} hover {theme}",preset.id);
                assert!(contrast_ratio(link_ink(&p),p.card)>=4.5,"{} link {theme}",preset.id);
            }
        }
        cfg.set_color(0,"35ac57".into());
        assert_eq!(effective_hex("light",&cfg),"35ac57");
        assert!(cfg.accent_preset.is_empty());
        save_preset(&mut cfg,Some(&PRESETS[0]));
        cfg.accent="222222".into();
        assert_eq!(effective_hex("light",&cfg),"222222");
    }
}

#[test]
fn accent_preview_uses_theme_background() {
    for theme in ["light","dark","oled","ny","ny_dark","glass_light","glass_dark"] {
        let p=palette(theme);
        for preset in &PRESETS {
            let sample=preset_chip(&p,preset);
            assert_eq!(sample.fill,p.bg);
            assert_eq!(Some(sample.ink),parse_hex(tone(theme,preset)));
        }
        assert_eq!(Chip::native(&p,p.accent).fill,p.bg);
    }
}
