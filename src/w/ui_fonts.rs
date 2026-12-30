//! UI-family selection only; title, media and subtitle font rendering lives elsewhere.
use crate::w::{GlassCombo as _, GlassUi as _};
use ab_glyph::{Font as _, FontArc};
use egui::{FontData, FontDefinitions, FontFamily, epaint::text::{FontTweak, VariationCoords}};
use std::{io::Read, path::{Path, PathBuf}, sync::Arc};

mod imported;
pub use imported::ImportedFont;

#[derive(Clone, Debug)]
struct ActiveFont {
    name: String,
    partial_cyrillic: bool,
    unavailable_file: bool,
}

const RUSSIAN: &str = "АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдеёжзийклмнопрстуфхцчшщъыьэюя0123456789";

pub const OPTIONS: &[(&str, &str, &str)] = &[
    ("auto", "Авто", "Стандартный шрифт приложения."),
    ("segoe", "Segoe UI", "Нейтральный системный шрифт Windows."),
    ("arial", "Arial", "Привычные, более широкие буквы."),
    ("bahn", "Bahnschrift", "Более компактный текст для плотных панелей."),
    ("builtin", "Встроенный", "Шрифт приложения, не зависит от Windows."),
];

fn face_files(key:&str) -> &'static [&'static str] {
    match key {
        "segoe" => &["SegUIVar.ttf", "segoeui.ttf"],
        "arial" => &["arial.ttf"],
        "bahn" => &["bahnschrift.ttf"],
        _ => &[],
    }
}

fn read_ui_face(dir:&Path, file:&str) -> Option<FontArc> {
    let font=FontArc::try_from_vec(face_data(dir,file)?).ok()?;
    RUSSIAN.chars().all(|c| font.glyph_id(c).0!=0).then_some(font)
}

pub fn available(dir:&Path, key:&str) -> bool {
    face_files(key).is_empty() || face_files(key).iter().any(|f|dir.join(f).is_file())
}

/// Return effective family and file; a missing/invalid requested font falls back to default.
fn effective(dir:&Path, selected:&str) -> (&'static str, Option<&'static str>) {
    if selected=="builtin" { return ("Встроенный",None); }
    let files=face_files(selected);
    let primary=files.iter().copied().chain(["SegUIVar.ttf","bahnschrift.ttf","segoeuib.ttf"])
        .find(|f| read_ui_face(dir,f).is_some());
    let name=match primary {
        Some("SegUIVar.ttf" | "segoeui.ttf" | "segoeuib.ttf")=>"Segoe UI",
        Some("arial.ttf")=>"Arial",
        Some("bahnschrift.ttf")=>"Bahnschrift",
        _=>"Встроенный",
    };
    (name, primary)
}

fn active_font(ctx:&egui::Context) -> ActiveFont {
    ctx.data(|d| d.get_temp(egui::Id::unique("active_app_ui_font"))).unwrap_or(ActiveFont {
        name: "Встроенный".into(), partial_cyrillic: false, unavailable_file: false,
    })
}

fn face_data(dir:&Path, file:&str) -> Option<Vec<u8>> {
    const LIMIT: u64 = 32 * 1024 * 1024;
    let file = std::fs::File::open(dir.join(file)).ok()?;
    if !file.metadata().ok()?.is_file() { return None; }
    let mut data = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= LIMIT).then_some(data)
}

fn definitions(dir:&Path, selection:&str) -> (FontDefinitions, &'static str) {
    let mut defs = FontDefinitions::default();
    let mut prop = vec![];
    let mut bold = vec![];
    let (label, effective)=effective(dir,selection);
    if let Some((file, bytes))=effective.and_then(|f| face_data(dir,f).map(|d|(f,d))) {
        let variable=match file {
            "SegUIVar.ttf"=>Some((400.,600.,true)),
            "bahnschrift.ttf"=>Some((600.,700.,false)),
            _=>None,
        };
        let blob:egui::epaint::text::Blob=Arc::new(bytes);
        if let Some((regular,heavy, optical))=variable {
            for (name,weight) in [("selected_regular",regular),("selected_bold",heavy)] {
                let coords=if optical { VariationCoords::new([(b"wght",weight),(b"opsz",10.5)]) }
                    else { VariationCoords::new([(b"wght",weight)]) };
                let font=FontData::from_blob(blob.clone(),0).tweak(FontTweak {coords,..Default::default()});
                defs.font_data.insert(name.into(),Arc::new(font));
            }
        } else {
            let bold_file=match file {"arial.ttf"=>"arialbd.ttf","segoeui.ttf"=>"segoeuib.ttf", _=>file};
            let bold_data=read_ui_face(dir,bold_file).and_then(|_|face_data(dir,bold_file));
            defs.font_data.insert("selected_regular".into(),Arc::new(FontData::from_blob(blob.clone(),0)));
            defs.font_data.insert("selected_bold".into(),Arc::new(
                bold_data.map(FontData::from_owned).unwrap_or_else(||FontData::from_blob(blob,0))));
        }
        prop.push("selected_regular".into());
        bold.push("selected_bold".into());
    }
    if let Some(b) = face_data(dir,"seguiemj.ttf") {
        defs.font_data.insert("emoji".into(), Arc::new(FontData::from_owned(b)));
        prop.push("emoji".into());
        bold.push("emoji".into());
    }
    if let Some(b) = face_data(dir,"seguisym.ttf") {
        defs.font_data.insert("sym".into(), Arc::new(FontData::from_owned(b)));
        prop.push("sym".into());
        bold.push("sym".into());
    }
    // иконки Phosphor лежат в личной зоне Юникода. Ставим их первыми: в Segoe UI Symbol и Emoji
    // в той же зоне свои значки, и они перебивали бы иконки. Буквы в Phosphor нет, текст идёт дальше.
    let icons = FontData::from_static(include_bytes!("../../assets/Phosphor.ttf")).tweak(FontTweak { y_offset_factor: 0.06, ..Default::default() });
    defs.font_data.insert("icons".into(), Arc::new(icons));
    prop.insert(0, "icons".into());
    bold.insert(0, "icons".into());
    let base = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let f = defs.families.entry(FontFamily::Proportional).or_default();
    *f = prop.iter().cloned().chain(base.iter().cloned()).collect();
    defs.families.insert(FontFamily::Name("bold".into()), bold.into_iter().chain(base).collect());
    if let Some(b) = face_data(dir,"consola.ttf") {
        defs.font_data.insert("mono".into(), Arc::new(FontData::from_owned(b)));
        defs.families.entry(FontFamily::Monospace).or_default().insert(0, "mono".into());
    }
    (defs,label)
}

fn configured_definitions(system: &Path, owned: &Path, selection: &str, fonts: &[ImportedFont]) -> (FontDefinitions, ActiveFont) {
    let is_import = selection.starts_with("file:");
    let (mut defs, system_label) = definitions(system, if is_import { "auto" } else { selection });
    let mut active = ActiveFont { name: system_label.into(), partial_cyrillic: false, unavailable_file: is_import };
    if let Some(font) = imported::selected(fonts, selection)
        && let Some((bytes, full_cyrillic)) = imported::load(owned, font) {
        let face = FontData::from_owned(bytes).tweak(FontTweak { hinting: Some(false), ..Default::default() });
        defs.font_data.insert("ui_imported".into(), Arc::new(face));
        for family in [FontFamily::Proportional, FontFamily::Name("bold".into())] {
            // Phosphor icons are first; automatic and bundled families are glyph fallback.
            defs.families.get_mut(&family).unwrap().insert(1, "ui_imported".into());
        }
        active = ActiveFont {
            name: font.display_name(), partial_cyrillic: !full_cyrillic, unavailable_file: false,
        };
    }
    (defs, active)
}

fn apply_at(ctx: &egui::Context, system: &Path, owned: &Path, selection: &str, fonts: &[ImportedFont]) {
    let (defs,active) = configured_definitions(system,owned,selection,fonts);
    ctx.set_fonts(defs);
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("active_app_ui_font"),active));
    ctx.request_repaint();
}

#[cfg(test)]
pub fn setup(ctx: &egui::Context, selection: &str) {
    apply_at(ctx,&crate::paint::fonts_dir(),&imported::directory(),selection,&[]);
}

pub fn setup_config(ctx: &egui::Context, cfg: &crate::store::Config) {
    apply_at(ctx,&crate::paint::fonts_dir(),&imported::directory(),&cfg.ui_font,&cfg.imported_ui_fonts);
}

pub fn settings(ui: &mut egui::Ui, p: &super::Pal, cfg: &mut crate::store::Config) {
    settings_at(ui,p,cfg,&crate::paint::fonts_dir(),&imported::directory(),|| {
        rfd::FileDialog::new().add_filter(crate::t("Шрифты TTF и OTF"), &["ttf","otf"]).pick_file()
    });
}

fn settings_at(ui: &mut egui::Ui, p: &super::Pal, cfg: &mut crate::store::Config, system: &Path, owned: &Path, pick: impl FnOnce() -> Option<PathBuf>) {
    let msg_id = egui::Id::unique("ui_font_settings_error");
    let mut error = ui.ctx().data(|d| d.get_temp::<String>(msg_id));
    let mut next = cfg.ui_font.clone();
    let selected = imported::selected(&cfg.imported_ui_fonts,&cfg.ui_font)
        .map(ImportedFont::display_name)
        .unwrap_or_else(|| OPTIONS.iter().find(|x| x.0 == cfg.ui_font).map_or(crate::t("Авто"),|x|crate::t(x.1)).into());
    let combo_width = (ui.available_width() - 140. - 2. * ui.spacing().item_spacing.x
        - super::button_width(ui, "Сбросить")).clamp(115., 225.);
    let mut reload = false;
    ui.horizontal_wrapped(|ui| {
        super::form_label(ui,p,"Шрифт интерфейса",140.,false);
        let combo=ui.scope(|ui| {
            ui.visuals_mut().widgets.inactive.bg_stroke=super::accent_ui::picker_edge(p);
            ui.visuals_mut().widgets.hovered.bg_stroke=egui::Stroke::new(1.,p.text);
            egui::ComboBox::from_id_salt("appearance_ui_font")
                .selected_text(super::accent_ui::combo_value(ui, &selected, combo_width, false))
                .width(combo_width).wrap_mode(egui::TextWrapMode::Truncate)
                .show_combo(ui,|ui| {
                for &(key,name,detail) in OPTIONS {
                    let row = ui.fc_add(available(system,key), egui::Button::selectable(key==cfg.ui_font,crate::t(name)), key==cfg.ui_font)
                        .on_hover_text(crate::t(detail)).on_disabled_hover_text(crate::t("Этот шрифт не установлен в Windows."));
                    if row.clicked() { next=key.into(); error=None; }
                }
                if !cfg.imported_ui_fonts.is_empty() { ui.separator(); }
                for font in cfg.imported_ui_fonts.iter().take(imported::MAX_FONTS) {
                    let key=font.key();
                    let name=font.display_name();
                    if ui.fc_add(true, egui::Button::selectable(key==cfg.ui_font,&name).wrap_mode(egui::TextWrapMode::Truncate), key==cfg.ui_font)
                        .on_hover_text(name).clicked() { next=key; error=None; }
                }
                }).response
        }).inner;
        super::accent_ui::describe_picker(&combo, crate::tf!("Шрифт интерфейса: {selected}"), &selected);
        if combo.has_focus(){
            ui.painter().rect_stroke(combo.rect.shrink(1.),egui::CornerRadius::same(6),egui::Stroke::new(1.5,p.text),egui::StrokeKind::Inside);
        }
        if ui.add_enabled_ui(cfg.ui_font != "auto", |ui| {
            super::button(ui, p, "Сбросить", super::Kind::Soft)
        }).inner.clicked() {
            next="auto".into();
            error=None;
        }
        if super::button(ui,p,"Добавить файл…",super::Kind::Soft).on_hover_text(crate::t("Локальный .TTF или .OTF, до 16 МБ")).clicked()
            && let Some(path)=pick() {
            match imported::import(owned,&path,&cfg.imported_ui_fonts) {
                Ok(font) => {
                    next=font.key();
                    if !cfg.imported_ui_fonts.iter().any(|old| old.sha256==font.sha256) { cfg.imported_ui_fonts.push(font); }
                    reload=true;
                    error=None;
                }
                Err(message) => error=Some(message.into()),
            }
        }
        if let Some(font)=imported::selected(&cfg.imported_ui_fonts,&cfg.ui_font).cloned()
            && super::button(ui,p,"Удалить копию",super::Kind::Soft)
                .on_hover_text(crate::t("Удалить только копию этого шрифта в FastClipper. Исходный файл останется.")).clicked() {
            match imported::remove(owned,&font) {
                Ok(()) => {
                    cfg.imported_ui_fonts.retain(|old| old.sha256!=font.sha256);
                    next="auto".into();
                    error=None;
                }
                Err(message) => error=Some(message.into()),
            }
        }
        // The size limit is also part of the import button's tooltip. Never
        // wrap it onto a line of its own ahead of the specimen.
        let formats = crate::t("TTF / OTF · до 16 МБ");
        let needed = ui.painter().layout_no_wrap(formats.into(), super::f(super::T_HINT), p.muted).size().x;
        if ui.available_width() >= needed + 4. {
            super::label(ui, p, formats, super::T_HINT, true);
        }
    });
    if next != cfg.ui_font || reload {
        cfg.ui_font=next;
        apply_at(ui.ctx(),system,owned,&cfg.ui_font,&cfg.imported_ui_fonts);
    }
    if let Some(error)=error {
        ui.ctx().data_mut(|d| d.insert_temp(msg_id,error.clone()));
        ui.add(egui::Label::new(egui::RichText::new(error).color(p.danger)).wrap());
    } else {
        ui.ctx().data_mut(|d| d.remove::<String>(msg_id));
    }
    let active=active_font(ui.ctx());
    let display = if active.name == "Встроенный" { crate::t("Встроенный") } else { &active.name };
    if active.unavailable_file {
        super::wrap(ui,p,crate::t("Файл шрифта недоступен. Используется стандартный шрифт."),super::T_HINT,true);
    } else if active.partial_cyrillic {
        super::wrap(ui,p,crate::t("Некоторые русские буквы и цифры показаны стандартным шрифтом."),super::T_HINT,true);
    }

    let sample_id=egui::Id::unique("ui_font_sample_text");
    let mut sample=ui.ctx().data(|d| d.get_temp::<String>(sample_id))
        .unwrap_or_else(||crate::t("Прямой эфир · Лучшие моменты · 01:24:05").into());
    let sample_label = ui.horizontal_wrapped(|ui| {
        let label = super::label(ui, p, crate::t("Введите текст для проверки"), super::T_TEXT, false);
        super::label(ui, p, crate::tf!("Сейчас: {}",display), super::T_HINT, true);
        label
    }).inner;
    let specimen = super::edit_field(ui,p,true,egui::TextEdit::multiline(&mut sample).id(sample_id).char_limit(240)
        .desired_rows(2).desired_width(ui.available_width())
        .font(super::f(super::T_TEXT))
        .hint_text(crate::t("Введи свой текст для проверки шрифта"))).labelled_by(sample_label.id);
    if specimen.changed(){ui.ctx().data_mut(|d|d.insert_temp(sample_id,sample));}
    super::wrap(ui,p,crate::t("Меняется только интерфейс. Текст в видео и субтитры не меняются."),super::T_HINT,true);
}

#[test]
fn unavailable_or_unknown_font_falls_back_and_keeps_cyrillic_icons() {
    let absent=Path::new("__nonexistent_font_directory__");
    for key in ["auto","unexpected","arial","builtin"] {
        let (d,label)=definitions(absent,key);
        assert_eq!(label,"Встроенный");
        assert_eq!(d.families[&FontFamily::Proportional][0],"icons");
        assert_eq!(d.families[&FontFamily::Name("bold".into())][0],"icons");
        let ctx=egui::Context::default();
        ctx.set_fonts(d);
        let mut output=ctx.run_ui(egui::RawInput::default(),|ui| {
            let ctx=ui.ctx();
            assert!(ctx.fonts_mut(|f| RUSSIAN.chars().chain(['\u{e4f6}']).all(|c| f.has_glyph(&egui::FontId::proportional(14.),c))));
        });
        output.textures_delta.clear();
    }
}

#[test]
fn explicit_local_family_is_selected_only_for_ui() {
    let dir=crate::paint::fonts_dir();
    if !dir.join("arial.ttf").is_file() { return; }
    let (d,label)=definitions(&dir,"arial");
    assert_eq!(label,"Arial");
    assert_eq!(d.families[&FontFamily::Proportional][0],"icons");
    assert_eq!(d.families[&FontFamily::Proportional][1],"selected_regular");
    assert_eq!(d.families[&FontFamily::Name("bold".into())][0],"icons");
    assert_eq!(d.families[&FontFamily::Name("bold".into())][1],"selected_bold");
    let ctx=egui::Context::default();
    setup(&ctx,"arial");
    let mut output=ctx.run_ui(Default::default(), |ui| {
        assert_eq!(active_font(ui.ctx()).name,"Arial");
        assert!(ui.ctx().fonts_mut(|f| f.has_glyphs(&egui::FontId::proportional(14.),RUSSIAN)));
    });
    output.textures_delta.clear();
    let config=crate::store::Config {ui_font:"arial".into(),..Default::default()};
    let raw=serde_json::to_string(&config).unwrap();
    let restored:crate::store::Config=serde_json::from_str(&raw).unwrap();
    assert_eq!(restored.ui_font,"arial");
    let old:crate::store::Config=serde_json::from_str("{}").unwrap();
    assert_eq!(old.ui_font,"auto");
}

#[cfg(test)]
mod import_tests {
    use super::*;
    use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, vec2};
    use std::{cell::RefCell, fs};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path=std::env::temp_dir().join(format!("fc-ui-font-{:016x}",rand::random::<u64>()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn path(&self, name: &str) -> PathBuf { self.0.join(name) }
    }
    impl Drop for Fixture {
        fn drop(&mut self) { let _=fs::remove_dir_all(&self.0); }
    }

    fn bundled() -> Vec<u8> {
        FontDefinitions::default().font_data.into_values().find_map(|data| {
            let bytes=data.bytes();
            let font=FontArc::try_from_vec(bytes.to_vec()).ok()?;
            RUSSIAN.chars().all(|c| font.glyph_id(c).0!=0).then(||bytes.to_vec())
        }).expect("bundled Cyrillic font")
    }

    fn locate(output: &egui::FullOutput, text: &str) -> Pos2 {
        fn node(shape: &Shape, text: &str) -> Option<Pos2> {
            match shape {
                Shape::Text(t) if t.galley.job.text == text => Some(t.pos+t.galley.rect.center().to_vec2()),
                Shape::Vec(group) => group.iter().find_map(|s|node(s,text)),
                _ => None,
            }
        }
        output.shapes.iter().find_map(|s|node(&s.shape,text).filter(|&p|s.clip_rect.contains(p)))
            .unwrap_or_else(||panic!("missing visible control: {text}"))
    }

    fn setup_and_render(defs: FontDefinitions, ctx: &egui::Context) {
        ctx.set_fonts(defs);
        let mut out=ctx.run_ui(Default::default(),|ui| {
            let reg=egui::FontId::proportional(14.);
            assert!(ui.ctx().fonts_mut(|f| f.has_glyphs(&reg,RUSSIAN)));
            assert!(ui.ctx().fonts_mut(|f| f.has_glyph(&reg,'\u{e4f6}')));
            ui.label("Ёж · FastClipper · 24");
        });
        out.textures_delta.clear();
    }

    #[test]
    fn winter_font_preview_fits_the_visible_panel_at_125_percent() {
        let absent = Path::new("__nonexistent_font_directory__");
        let sample = egui::Id::unique("ui_font_sample_text");
        for language in [crate::i18n::Language::Ru, crate::i18n::Language::En] {
            crate::i18n::set(language);
            let ctx = egui::Context::default();
            apply_at(&ctx, absent, absent, "builtin", &[]);
            let p = super::super::palette("ny");
            super::super::apply_style(&ctx, &p);
            let mut cfg = crate::store::Config { ui_font: "builtin".into(), ..Default::default() };
            // Logical space from the top of the font controls to the bottom
            // of Settings in a 1360 × 820 winter window at 125 percent.
            let area = Rect::from_min_size(Pos2::ZERO, vec2(778., 122.));
            let raw = RawInput { screen_rect: Some(area), focused: true, ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| settings_at(ui, &p, &mut cfg, absent, absent, || None));
            out.textures_delta.clear();
            let label = locate(&out, crate::t("Введите текст для проверки"));
            let field = ctx.read_response(sample).expect("sample text field").rect;
            assert!(field.top() > label.y && field.height() >= 32., "{field:?} {label:?}");
            assert!(area.expand(0.5).contains_rect(field), "{language:?}: {field:?}");
        }
        crate::i18n::set(crate::i18n::Language::Ru);
    }

    #[test]
    fn preview_takes_two_lines_and_marks_the_focused_field() {
        let ctx = egui::Context::default();
        let absent = Path::new("__nonexistent_font_directory__");
        apply_at(&ctx, absent, absent, "auto", &[]);
        let p = super::super::palette("ny");
        super::super::apply_style(&ctx, &p);
        let sample = egui::Id::unique("ui_font_sample_text");
        ctx.data_mut(|d| d.insert_temp(sample, String::new()));
        let mut cfg = crate::store::Config::default();
        let mut frame = |events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(440., 400.))),
                focused: true, events, ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| settings_at(ui, &p, &mut cfg, absent, absent, || None));
            out.textures_delta.clear();
            out
        };
        locate(&frame(vec![]), crate::t("Введите текст для проверки"));
        ctx.memory_mut(|mem| mem.request_focus(sample));
        let text = "Первая строка\nSecond line";
        let out = frame(vec![Event::Paste(text.into())]);
        assert_eq!(ctx.data(|d| d.get_temp::<String>(sample)).as_deref(), Some(text));
        assert!(out.shapes.iter().any(|item| matches!(&item.shape, Shape::Rect(r)
            if r.rect.height() > 35. && (r.stroke.width - 1.5).abs() < 0.01)));
    }

    #[test]
    fn settings_import_cancel_reject_and_remove_use_only_app_owned_copy() {
        let tmp=Fixture::new();
        let sys=tmp.path("absent-windows-fonts");
        let owned=tmp.path("ui-fonts");
        let source=tmp.path("My font.TTF");
        let original=bundled();
        fs::write(&source,&original).unwrap();
        let invalid=tmp.path("broken.otf");
        fs::write(&invalid,b"not a font").unwrap();
        let oversized=tmp.path("too-large.ttf");
        fs::File::create(&oversized).unwrap().set_len(16*1024*1024+1).unwrap();
        let ctx=egui::Context::default();
        apply_at(&ctx,&sys,&owned,"auto",&[]);
        let pick=RefCell::new(None);
        let mut cfg=crate::store::Config::default();
        let p=super::super::palette("dark");

        let frame=|cfg: &mut crate::store::Config, events| {
            let input=RawInput { screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(440.,360.))),events,..Default::default() };
            let mut out=ctx.run_ui(input,|ui| settings_at(ui,&p,cfg,&sys,&owned,||pick.borrow_mut().take()));
            out.textures_delta.clear();
            out
        };
        let click=|cfg: &mut crate::store::Config, at| {
            let button=|pressed| Event::PointerButton { pos:at,button:PointerButton::Primary,pressed,modifiers:Modifiers::NONE };
            frame(cfg,vec![Event::PointerMoved(at),button(true)]);
            frame(cfg,vec![Event::PointerMoved(at),button(false)])
        };
        let import_at=locate(&frame(&mut cfg,vec![]),"Добавить файл…");
        click(&mut cfg,import_at); // cancellation
        assert_eq!(cfg.ui_font,"auto");
        assert!(!owned.exists());
        *pick.borrow_mut()=Some(invalid);
        let failed=click(&mut cfg,import_at);
        locate(&failed,"Не удалось открыть шрифт. Нужен исправный файл .TTF или .OTF.");
        assert_eq!(cfg.ui_font,"auto");
        assert!(!owned.exists());
        *pick.borrow_mut()=Some(oversized);
        click(&mut cfg,import_at);
        assert!(cfg.imported_ui_fonts.is_empty() && !owned.exists());
        *pick.borrow_mut()=Some(source.clone());
        click(&mut cfg,import_at);
        let selected=cfg.ui_font.clone();
        let imported=cfg.imported_ui_fonts[0].clone();
        assert_eq!(selected,imported.key());
        let cache=owned.join(format!("{}.font",imported.sha256));
        assert_eq!(fs::read(&cache).unwrap(),original);
        assert_eq!(fs::read(&source).unwrap(),original);
        assert!(!tmp.path("Шрифты").exists());
        let copied:crate::store::Config=serde_json::from_slice(&serde_json::to_vec(&cfg).unwrap()).unwrap();
        let (defs,active)=configured_definitions(&sys,&owned,&copied.ui_font,&copied.imported_ui_fonts);
        assert_eq!(active.name,"Файл: My font");
        assert!(!active.partial_cyrillic && !active.unavailable_file);
        assert_eq!(defs.families[&FontFamily::Proportional][..2],["icons","ui_imported"]);
        assert_eq!(defs.families[&FontFamily::Name("bold".into())][..2],["icons","ui_imported"]);
        assert!(!defs.families[&FontFamily::Monospace].contains(&"ui_imported".into()));
        let render=egui::Context::default();
        setup_and_render(defs,&render);

        let after=frame(&mut cfg,vec![]);
        click(&mut cfg,locate(&after,"Сбросить"));
        assert_eq!(cfg.ui_font,"auto");
        assert!(cache.is_file());
        *pick.borrow_mut()=Some(source.clone());
        click(&mut cfg,import_at);
        assert_eq!(cfg.imported_ui_fonts.len(),1);
        assert_eq!(cfg.ui_font,selected);
        let after=frame(&mut cfg,vec![Event::Key { key:Key::Escape,physical_key:None,pressed:true,repeat:false,modifiers:Modifiers::NONE }]);
        click(&mut cfg,locate(&after,"Удалить копию"));
        assert_eq!(cfg.ui_font,"auto");
        assert!(cfg.imported_ui_fonts.is_empty());
        assert!(!cache.exists());
        assert_eq!(fs::read(&source).unwrap(),original);
    }

    #[test]
    fn missing_invalid_or_mismatched_copies_keep_default_and_never_resolve_paths_from_config() {
        let tmp=Fixture::new();
        let sys=tmp.path("absent-system");
        let owned=tmp.path("ui-fonts");
        let source=tmp.path("local.ttf");
        let original=bundled();
        fs::write(&source,&original).unwrap();
        let font=imported::import(&owned,&source,&[]).unwrap();
        let cfg=[font.clone(), ImportedFont {sha256:"../local.ttf".into(),label:"unsafe".into()}];
        let key=font.key();
        let kept=owned.join(format!("{}.font",font.sha256));
        fs::write(&kept,b"damaged").unwrap();
        for selection in [key.as_str(),"file:../local.ttf","file:unknown"] {
            let (defs,active)=configured_definitions(&sys,&owned,selection,&cfg);
            assert!(active.unavailable_file);
            assert_eq!(active.name,"Встроенный");
            assert!(!defs.font_data.contains_key("ui_imported"));
        }
        imported::remove(&owned,&font).unwrap();
        assert!(configured_definitions(&sys,&owned,&key,&cfg).1.unavailable_file);
        assert_eq!(fs::read(&source).unwrap(),original);
    }

    #[test]
    #[ignore = "requires FC_UI_TEST_OTF and FC_UI_TEST_LATIN local fixtures"]
    fn native_otf_and_partial_cyrillic_use_the_same_font_fallback() {
        let tmp=Fixture::new();
        let sys=tmp.path("absent-system");
        let owned=tmp.path("ui-fonts");
        let otf=PathBuf::from(std::env::var_os("FC_UI_TEST_OTF").expect("local OpenType fixture"));
        let latin=PathBuf::from(std::env::var_os("FC_UI_TEST_LATIN").expect("local Latin-only fixture"));
        for (path,partial) in [(otf,false),(latin,true)] {
            let font=imported::import(&owned,&path,&[]).unwrap();
            let (defs,active)=configured_definitions(&sys,&owned,&font.key(),&[font]);
            assert_eq!(active.partial_cyrillic,partial);
            assert!(!active.unavailable_file);
            setup_and_render(defs,&egui::Context::default());
        }
    }
}
