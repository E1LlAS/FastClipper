//! Stable icon geometry with app-owned, semantic pointer transitions. Accent changes only ink.
use egui::{Color32, Context, Id, Pos2, Rect, Stroke, Ui, pos2, vec2};

// Storage, on-air, appearance, neural networks, application.
const SETTINGS_BASE: [u16; 5] = [0xe248, 0xe0f2, 0xe6c8, 0xe74e, 0xe5da];
const SETTINGS_HOVER: [u16; 5] = [0xe24a, 0xebaa, 0xe6f0, 0xe762, 0xe0f4];

// App-owned glyphs used by navigation, editor tools, buttons and cards. Alternates
// have the same meaning; status, platform, and unsafe action states stay invariant.
const COMMON: &[(u16, u16)] = &[
    (0xe3b4, 0xe3b2), // editing
    (0xe792, 0xe8c0), // recordings
    (0xe8c2, 0xe792), // video
    (0xe24a, 0xe25a), // folder
    (0xe256, 0xe260), // open folder
    (0xe19a, 0xe1a0), // history / clock
    (0xe34e, 0xe34a), // journal / report
    (0xe626, 0xe3f2), // frame
    (0xe48a, 0xe6ee), // text
    (0xe1a8, 0xe1a4), // captions
    (0xe622, 0xe2ca), // media layer
    (0xe5a2, 0xe466), // behind / layered background
    (0xe472, 0xe474), // picture lighting
    (0xe3d4, 0xe3d6), // adding
    (0xe08a, 0xe014), // undo
    (0xe08c, 0xe016), // redo
    (0xe464, 0xe296), // items grid
    (0xe30c, 0xea42), // search
    (0xe4d6, 0xe68e), // viewers
    (0xe224, 0xe222), // hiding / not watching
    (0xe182, 0xe184), // labeled apply / check
    (0xe06c, 0xe06a), // go / start
    (0xe2d6, 0xe2d4), // key
    (0xe5de, 0xe5dc), // external source / link
    (0xe326, 0xe584), // speech
    (0xe20c, 0xe20a), // download
    (0xe094, 0xe096), // refresh
    (0xe746, 0xe184), // select all
    (0xe3d0, 0xe3d2), // play when used as a button label
    (0xe0ea, 0xe0e8), // template / bookmark
    (0xe2e2, 0xe2e8), // link
    (0xe178, 0xe162), // chat
    (0xe236, 0xe23a), // document
    (0xe196, 0xe198), // clipboard
    (0xe946, 0xe956), // connection
    (0xe1d6, 0xe47a), // target
    (0xe50a, 0xe1d6), // center
    (0xe2e6, 0xe2e2), // join
    (0xe1ca, 0xe1cc), // copy
    (0xe6ee, 0xe48a), // fonts
    (0xe2ca, 0xe834), // images
    (0xe058, 0xe02c), // back
    (0xe08e, 0xe030), // move up
    (0xe03e, 0xe028), // move down
    (0xeae2, 0xe1fc), // drag grips
    (0xe138, 0xe120), // left chevron
    (0xe13a, 0xe12a), // right chevron
    (0xe136, 0xe11e), // down chevron
    (0xe13c, 0xe124), // up chevron
    (0xe1fe, 0xe204), // horizontal ellipsis, always three dots
    (0xe2ce, 0xe3e8), // explanatory icon, not status
    (0xe3e8, 0xe3e9), // help
    (0xe4f6, 0xe4f8), // close
    (0xe4a6, 0xe4a8), // delete (label unchanged)
    (0xe32a, 0xe32c), // minus
    (0xe4c2, 0xe4c4), // profile
    (0xe1d4, 0xe744), // crop
    (0xe3ec, 0xe1a4), // subtitles
    (0xe45e, 0xe3f0), // rectangle / full canvas
    (0xe872, 0xe6d6), // split layout
];

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Skin {
    calm: bool,
    pub(super) route: bool,
}

impl Skin {
    pub(super) fn from_cfg(cfg: &crate::store::Config) -> Self {
        Self {
            calm: cfg.logo_calm,
            route: false,
        }
    }

    fn key() -> Id { Id::unique("fc_app_icon_skin") }

    pub(super) fn store(self, ctx: &Context) {
        ctx.data_mut(|d| d.insert_temp(Self::key(), self));
    }

    pub(super) fn load(ctx: &Context) -> Self {
        ctx.data(|d| Self {
            route:d.get_temp::<bool>(Id::unique("fc_fixed_route_icon_slots")).unwrap_or_default(),
            ..d.get_temp(Self::key()).unwrap_or_default()
        })
    }

    pub(super) fn fixed_route_region<R>(ui:&mut Ui,draw:impl FnOnce(&mut Ui)->R)->R {
        let ctx=ui.ctx().clone();
        let key=Id::unique("fc_fixed_route_icon_slots");
        let previous=ctx.data_mut(|d|{
            let previous=d.get_temp::<bool>(key).unwrap_or_default();
            d.insert_temp(key,true);
            previous
        });
        let result=draw(ui);
        ctx.data_mut(|d|d.insert_temp(key,previous));
        result
    }

    pub(super) fn with_hover_policy<R>(ui: &mut Ui, static_icons: bool, draw: impl FnOnce(&mut Ui) -> R) -> R {
        let ctx = ui.ctx().clone();
        let key = Id::unique("fc_static_icon_region");
        let previous = ctx.data_mut(|d| {
            let previous = d.get_temp::<bool>(key).unwrap_or_default();
            d.insert_temp(key, static_icons);
            previous
        });
        let result = draw(ui);
        ctx.data_mut(|d| d.insert_temp(key, previous));
        result
    }

    pub(super) fn hover(self, ui: &Ui, hovered: bool) -> bool {
        hovered && !self.calm && ui.is_enabled() && ui.style().animation_time > 0.0
            && ui.input(|i| i.focused)
            && !ui.ctx().data(|d| d.get_temp::<bool>(Id::unique("fc_static_icon_region")).unwrap_or_default())
    }

    pub(super) fn glyph(self, base: char, hovered: bool, clips: bool) -> char {
        let n = base as u32;
        let Ok(n) = u16::try_from(n) else { return base };
        // One semantic exception: cutting actions retain scissors; the Clips
        // navigation label represents a finished video while hovered.
        if n == 0xeae0 {
            return if clips && hovered { rune(0xe8c2) } else { base };
        }
        // History uses a gentle local emphasis, not an unrelated glyph swap.
        if !hovered { return base; }
        if n == 0xe19a {
            return if self.route {rune(0xe1a0)} else {base};
        }
        if let Some(col) = SETTINGS_BASE.iter().position(|&key| n == key) {
            return rune(SETTINGS_HOVER[col]);
        }
        COMMON.iter().find(|row| row.0 == n).map_or(base, |&(_, glyph)| rune(glyph))
    }

    /// VKUI's official MIT gear_outline_24. The white alpha is generated from
    /// the pinned SVG: same geometry, any theme ink, no SVG parser/network at runtime.
    pub(super) fn gear(ui: &Ui, at: Pos2, size: f32, ink: Color32, progress: f32) -> bool {
        use egui::{ColorImage, TextureHandle, TextureOptions, pos2};
        use egui::epaint::Mesh;
        let key = Id::unique("fc_vkui_gear_outline_24");
        let texture = if let Some(tex) = ui.ctx().data(|d| d.get_temp::<TextureHandle>(key)) {
            tex
        } else {
            let Ok(decoded) = image::load_from_memory_with_format(
                include_bytes!("../../assets/VKUI-gear-outline-24.png"), image::ImageFormat::Png
            ) else { return false; };
            let pixels = decoded.to_rgba8();
            let img = ColorImage::from_rgba_unmultiplied(
                [pixels.width() as usize, pixels.height() as usize], pixels.as_raw()
            );
            let tex = ui.ctx().load_texture("VKUI gear outline", img, TextureOptions::LINEAR);
            ui.ctx().data_mut(|d| d.insert_temp(key, tex.clone()));
            tex
        };
        let rect = Rect::from_center_size(at, vec2(size,size));
        let mut mesh = Mesh::with_texture(texture.id());
        mesh.add_rect_with_uv(rect, Rect::from_min_max(Pos2::ZERO, pos2(1.,1.)), ink);
        if progress != 0.0 {
            mesh.rotate(egui::emath::Rot2::from_angle(progress * std::f32::consts::PI), at);
        }
        ui.painter().add(egui::Shape::mesh(mesh));
        true
    }

    /// The folder family uses one optical envelope, not four unrelated font
    /// outlines. Opening/closing the flap never changes the top tab, bottom
    /// baseline, or hit target, on both navigation rows and Desktop tiles.
    pub(super) fn folder(ui: &Ui, at: Pos2, size: f32, ink: Color32, glyph: char) {
        let (tab, flap, seam) = match glyph {
            '\u{e25a}' => (-0.12, 0.06, 0.14),
            '\u{e256}' => (-0.04, 0.12, 0.03),
            '\u{e260}' => (-0.19, 0.08, 0.23),
            _ => (-0.13, 0.0, 0.0),
        };
        let v = |x, y| at + vec2(x, y) * size;
        let pen = Stroke::new((size * 0.080).clamp(0.9, 2.4), ink);
        let body = if flap == 0.0 {
            vec![v(-0.45,0.27), v(-0.45,-0.27), v(-0.38,-0.34), v(tab,-0.34),
                 v(tab+0.07,-0.22), v(0.38,-0.22), v(0.45,-0.15), v(0.45,0.27),
                 v(0.38,0.34), v(-0.38,0.34)]
        } else {
            vec![v(-0.45,0.24), v(-0.45,-0.27), v(-0.38,-0.34), v(tab,-0.34),
                 v(tab+0.07,-0.22), v(0.32,-0.22), v(0.37,-0.16), v(0.37,-0.04),
                 v(0.45,-0.04), v(0.45,0.02), v(0.36-flap,0.31),
                 v(0.30-flap,0.34), v(-0.37,0.34)]
        };
        ui.painter().add(egui::Shape::closed_line(body, pen));
        if flap != 0.0 {
            ui.painter().add(egui::Shape::line(vec![v(-0.39,0.16), v(-0.27+flap,-0.04),
                v(seam,-0.04-flap/3.0), v(0.37,-0.04)], pen));
        }
    }

    pub(super) fn help_outline(self, ui: &Ui, at: Pos2, size: f32, ink: Color32) {
        // The help outline is fixed; the question/check detail uses its own hover transition.
        let q = size / 17.0;
        let p = |x: f32, y: f32| pos2(at.x + x * q, at.y + y * q);
        let turn = 1.7;
        let tail = -3.8;
        let points = [
            p(-7.0 + turn,-6.0), p(7.0 - turn,-6.0), p(7.0,-6.0+turn),
            p(7.0,3.8-turn), p(7.0-turn,3.8), p(tail+1.4,3.8),
            p(tail,6.8), p(tail-1.6,3.8), p(-7.0+turn,3.8),
            p(-7.0,3.8-turn), p(-7.0,-6.0+turn),
        ];
        let stroke = Stroke::new((q * 1.3).max(0.9), ink);
        ui.painter().add(egui::Shape::closed_line(points.to_vec(), stroke));
    }

    pub(super) fn help_mark(self, ui: &Ui, at: Pos2, size: f32, ink: Color32, checked: bool) {
        let q = size / 17.0;
        let p = |x: f32, y: f32| pos2(at.x + x * q, at.y + y * q);
        let stroke = Stroke::new((q * 1.3).max(0.9), ink);
        if checked {
            ui.painter().add(egui::Shape::line(vec![p(-3.2,-0.5),p(-1.0,1.3),p(3.2,-3.0)],stroke));
        } else {
            ui.painter().add(egui::Shape::line(vec![
                p(-2.0,-2.5), p(-1.2,-3.4), p(1.3,-3.4),
                p(2.1,-2.5), p(1.4,-1.3), p(0.0,-0.6), p(0.0,0.2),
            ],stroke));
            ui.painter().circle_filled(p(0.0,1.75),0.65*q,ink);
        }
    }
}

/// Ordinary shortcuts with no unambiguous substitute. Do not recruit warning,
/// stop, delete/clear, ordered handles, system markers, or external brands.
pub(super) fn subtle_fallback(base: char) -> bool {
    matches!(base, '\u{e19a}' | '\u{e6a2}' | '\u{e220}') // history, find moments, follow/view
}

fn rune(n: u16) -> char {
    char::from_u32(u32::from(n)).expect("bundled icon code point")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ab_glyph::{Font, FontRef};

    #[test]
    fn stable_shapes_use_bundled_glyphs_and_keep_their_pointer_transitions() {
        let font = FontRef::try_from_slice(include_bytes!("../../assets/Phosphor.ttf")).unwrap();
        for n in COMMON.iter().flat_map(|&(base, hover)| [base, hover])
            .chain(SETTINGS_BASE).chain(SETTINGS_HOVER)
        {
            assert_ne!(font.glyph_id(rune(n)).0, 0, "missing bundled PUA U+{n:X}");
        }
        let skin = Skin::default();
        let neural = super::super::icon_for("Нейросети").unwrap();
        assert_eq!(skin.glyph(neural, false, false), rune(0xe74e));
        assert_eq!(skin.glyph(neural, true, false), rune(0xe762));
        for (base, hover) in SETTINGS_BASE.into_iter().zip(SETTINGS_HOVER) {
            assert_eq!(skin.glyph(rune(base), false, false), rune(base));
            assert_eq!(skin.glyph(rune(base), true, false), rune(hover));
        }
        assert_eq!(skin.glyph(rune(0xeae0), false, true), rune(0xeae0));
        assert_eq!(skin.glyph(rune(0xeae0), true, true), rune(0xe8c2));
        assert_eq!(skin.glyph(rune(0xeae0), true, false), rune(0xeae0));
        assert_eq!(skin.glyph(rune(0xe5ce), true, false), rune(0xe5ce)); // Twitch remains a brand
        assert_eq!(skin.glyph(rune(0xe19a), true, false), rune(0xe19a)); // History uses emphasis only.
    }

    #[test]
    fn changing_accent_has_no_effect_on_resting_or_hovered_icon_geometry() {
        let tones = [("", ""), ("azure", "529ef4"), ("fuchsia", "d76abe"),
            ("indigo", "1d49a7"), ("spectrum", "ffc000"), ("mono", "000000"),
            ("scarlet", "f10200"), ("honey", "e6cb57"), ("lime", "bcce61"), ("", "15aa86")];
        for theme in ["dark", "light", "glass_light", "glass_dark"] {
            for calm in [false, true] {
                let mut cfg = crate::store::Config { theme: theme.into(), logo_calm: calm, ..Default::default() };
                let expected = Skin::from_cfg(&cfg);
                for (id, value) in tones {
                    cfg.accent_preset = id.into();
                    cfg.accent = value.into();
                    let actual = Skin::from_cfg(&cfg);
                    assert!(actual == expected, "{theme} {id} {value}");
                    for base in COMMON.iter().map(|x| x.0).chain(SETTINGS_BASE).chain([0xeae0,0xe210]) {
                        for hovered in [false, true] {
                            for clips in [false, true] {
                                assert_eq!(actual.glyph(rune(base), hovered, clips), expected.glyph(rune(base), hovered, clips));
                            }
                        }
                    }
                }
            }
        }
    }
}
