//! One layout for subtitles in the preview and in the encoded clip.
//! Newlines divide baselines. Typing and word effects use one cue clock.
use super::*;
use ab_glyph::FontVec;
use std::borrow::Cow;
mod layout;
use layout::Layout;

const FIRST_ROW: f32 = 1.45;
const LEADING: f32 = 1.10;
const MIN_NOMINAL_PX: f32 = 8.;
const WORD_ZOOM: f32 = 1.22;
mod runs;
use runs::PaintLine;

impl Edit {
    pub fn sub_text(&self, p: &Phrase) -> String {
        let (first, second) = self.caption_parts(p);
        let mut text = self.styled_caption(first);
        if let Some(translation) = second {
            text.push('\n');
            text.push_str(&self.styled_caption(Cow::Borrowed(translation)));
        }
        text
    }

    fn styled_caption(&self, text: Cow<'_, str>) -> String {
        let text = if self.sub.upper {
            text.to_uppercase()
        } else {
            text.into_owned()
        };
        if text.contains(['\r', '\t']) {
            text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', " ")
        } else {
            text
        }
    }

    pub fn sub_at(&self, pos: f64) -> Option<&Phrase> {
        self.sub_index_at(pos).map(|i| &self.subs[i])
    }

    pub fn sub_strip_h(&self, w: u32) -> u32 {
        let (ow, oh) = self.out_size();
        let extra = if self.sub.plate {
            2. * self.sub.pad_y as f32
        } else {
            0.
        };
        let mut body = self.sub.size.clamp(8., 240.) * 2.8;
        if self.caption_mode == CaptionMode::Both {
            // Small source-sized exports still use the minimum physical font
            // size. Leave room for a two-line SRT cue plus its translation,
            // including word zoom. Scale that same allowance into the preview.
            let minimum = MIN_NOMINAL_PX * (FIRST_ROW + 2. * LEADING) * WORD_ZOOM;
            body = body.max(minimum * 1080. / ow.max(1) as f32);
        }
        let height = (((body + extra) * w as f32 / 1080.) as u32 / 2 * 2 + 8).max(16);
        let visible = ((oh as f64 * w as f64 / ow.max(1) as f64) as u32 / 2 * 2).max(2);
        height.min(visible)
    }

    pub fn sub_px(&self, text: &str, w: u32) -> f32 {
        let Some(font) = paint::font(&self.sub.font) else {
            return 0.;
        };
        self.caption_plan(&font, text, w).map_or(0., |plan| plan.size)
    }

    // Break lines at the output resolution. A resized preview scales the
    // finished plan, including its typewriter and karaoke coordinates.
    pub(super) fn caption_plan<'a>(&self, font: &FontVec, text: &'a str, w: u32) -> Option<Layout<'a>> {
        let ow = self.out_size().0.max(1);
        let (px, py) = self.plate_padding(ow);
        let zoom = match self.sub.anim.as_str() {
            "Слово крупнее" => WORD_ZOOM,
            "Выскакивает" | "Пульсирует" => 1.07,
            _ => 1.,
        };
        let width = (ow as f32 * 0.94 - 2. * px - 2.).max(1.) / zoom;
        let height = (self.sub_strip_h(ow) as f32 - 2. * py - 4.).max(1.) / zoom;
        let nominal = (self.sub.size.clamp(8., 240.) * ow as f32 / 1080.).max(MIN_NOMINAL_PX);
        let mut plan = layout::fit(font, text, nominal, width, height)?;
        plan.size *= w as f32 / ow as f32;
        Some(plan)
    }

    fn plate_padding(&self, w: u32) -> (f32, f32) {
        let k = if self.sub.plate { w as f32 / 1080. } else { 0. };
        (self.sub.pad_x as f32 * k, self.sub.pad_y as f32 * k)
    }

    pub fn sub_word(&self, p: &Phrase, u: f64) -> i32 {
        Self::word_at(&self.styled_caption(self.caption_parts(p).0), p, u)
    }

    fn word_at(text: &str, p: &Phrase, u: f64) -> i32 {
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() {
            return -1;
        }
        let total: usize = words.iter().map(|w| w.chars().count() + 1).sum();
        let dur = (p.t1 - p.t0).max(f64::EPSILON);
        let mut acc = 0.0;
        for (i, w) in words.iter().enumerate() {
            acc += (w.chars().count() + 1) as f64 / total as f64 * dur;
            if u < acc {
                return i as i32;
            }
        }
        words.len() as i32 - 1
    }

    // Both languages start at the cue's first frame. Explicit line breaks
    // inside either text continue that language's animation.
    fn animate_caption_text(&self, p: &Phrase, u: f64, typing: bool, state: &mut SubSt) {
        if !typing && self.caption_mode != CaptionMode::Both {
            state.word = self.sub_word(p, u);
            return;
        }
        let (first, second) = self.caption_parts(p);
        let first = self.styled_caption(first);
        let cursor = |text: &str| {
            if !typing {
                return (Self::word_at(text, p, u), -1);
            }
            let n = text.chars().count();
            let dur = (p.t1 - p.t0).max(0.2);
            let per = (dur * 0.6 / n.max(1) as f64).min(0.045);
            let c = ((u / per) as usize).min(n);
            (-1, if c >= n { -1 } else { c as i32 })
        };
        (state.word, state.chars) = cursor(&first);
        if let Some(translation) = second {
            let (word, chars) = cursor(&self.styled_caption(Cow::Borrowed(translation)));
            let first_char = first.chars().count() + 1;
            state.translation = Some(TranslationCursor {
                first_char,
                word: if word < 0 { -1 } else { first.split_whitespace().count() as i32 + word },
                chars: if chars < 0 { -1 } else { first_char as i32 + chars },
            });
        }
    }

    /// Состояние анимации фразы через u секунд после начала. None — в покое.
    pub fn sub_state(&self, p: &Phrase, u: Option<f64>) -> SubSt {
        let anim = self.sub.anim.as_str();
        let mut rest = SubSt {
            scale: 1.0,
            alpha: 1.0,
            drop: 0.0,
            word: -1,
            dx: 0.0,
            chars: -1,
            translation: None,
        };
        if sub_words_anim(anim) {
            self.animate_caption_text(p, u.unwrap_or(0.).max(0.), false, &mut rest);
            return rest;
        }
        let Some(u) = u else { return rest };
        // An entrance effect can hide the entire cue if only one or two
        // samples exist. Keep word highlighting on its original clock.
        if p.t1 - p.t0 <= 2. / 30. && !sub_live_anim(anim) {
            return rest;
        }
        if anim == "Печатается" {
            self.animate_caption_text(p, u, true, &mut rest);
            return rest;
        }
        let r2 = |v: f32| (v * 100.0).round() / 100.0;
        let tt = u as f32;
        match anim {
            // идут всю фразу; значения округлены, поэтому кадров в сохранении немного
            "Пульсирует" => {
                return SubSt {
                    scale: r2(1.0 + 0.06 * (tt * std::f32::consts::TAU * 1.6).sin()),
                    ..rest
                };
            }
            "Дрожит" => {
                return SubSt {
                    dx: r2(0.006 * (tt * 47.0).sin()),
                    drop: r2(0.04 * (tt * 39.0).cos()),
                    ..rest
                };
            }
            _ => {}
        }
        if anim == "Без анимации"
            || u >= SUB_IN * if anim == "Прыгает" { 2.5 } else { 1.0 }
        {
            return rest;
        }
        let k = (u / SUB_IN).clamp(0.0, 1.0) as f32;
        let e = 1.0 - (1.0 - k).powi(3);
        match anim {
            "Падает сверху" => SubSt {
                alpha: r2((k * 2.0).min(1.0)),
                drop: r2(-0.6 * (1.0 - e)),
                ..rest
            },
            "Прыгает" => {
                let kb = (u / (SUB_IN * 2.5)).clamp(0.0, 1.0) as f32;
                SubSt {
                    alpha: r2((kb * 5.0).min(1.0)),
                    drop: r2(-0.45 * (1.0 - kb) * (kb * std::f32::consts::PI * 3.0).sin().abs()),
                    ..rest
                }
            }
            "Выскакивает" => SubSt {
                scale: r2(0.6 + 0.4 * e + 0.1 * (std::f32::consts::PI * k).sin()),
                alpha: r2((k * 3.0).min(1.0)),
                ..rest
            },
            "Проявляется" => SubSt { alpha: r2(k), ..rest },
            "Выезжает сбоку" => SubSt {
                alpha: r2((k * 2.0).min(1.0)),
                dx: r2(-0.6 * (1.0 - e)),
                ..rest
            },
            _ => SubSt {
                alpha: r2((k * 2.0).min(1.0)),
                drop: r2(0.35 * (1.0 - e)),
                ..rest
            },
        }
    }

    pub fn sub_image(&self, phrase: &Phrase, w: u32, state: SubSt) -> RgbaImage {
        let text = self.sub_text(phrase);
        if !text.trim().is_empty()
            && let Some(font) = paint::font(&self.sub.font)
            && let Some(plan) = self.caption_plan(&font, &text, w)
        {
            return self.paint_caption(&font, &plan, w, state, phrase.speaker);
        }
        RgbaImage::new(w, self.sub_strip_h(w))
    }

    pub(crate) fn caption_color(&self, speaker: u8) -> &str {
        const COLORS: [&str; crate::subs::speakers::MAX as usize] =
            ["#65D7FF", "#FF8FC5", "#9EEF8E", "#FFB66C", "#C7A4FF", "#54EFDA"];
        if self.speaker_colors && speaker > 0
            && let Some(color) = COLORS.get(usize::from(speaker - 1)) {
            return color;
        }
        &self.sub.color
    }

    pub(super) fn paint_caption(&self, font: &FontVec, plan: &Layout<'_>, w: u32, state: SubSt, speaker: u8) -> RgbaImage {
        let SubSt {
            scale,
            alpha,
            drop,
            word,
            dx,
            chars,
            translation,
        } = state;
        let height = self.sub_strip_h(w);
        let mut image = RgbaImage::new(w, height);
        let base = plan.size;
        let size = (base * scale).max(0.5);
        let fill = paint::color(self.caption_color(speaker));
        let dark = if fill == [0, 0, 0] {
            [255, 255, 255]
        } else {
            [0, 0, 0]
        };
        let (asc, desc) = paint::vmetrics(font, size);
        let cap = asc * 0.72;
        let center = w as f32 * (0.5 + dx);

        let zoom = if self.sub.anim == "Слово крупнее" {
            WORD_ZOOM
        } else {
            1.
        };
        let karaoke = self.sub.anim == "Караоке";
        let lines: Vec<_> = plan
            .rows
            .iter()
            .map(|line| {
                let (word, chars) = translation
                    .filter(|cursor| line.first_char >= cursor.first_char)
                    .map_or((word, chars), |cursor| (cursor.word, cursor.chars));
                PaintLine::new(line, font, size, zoom, karaoke, word, chars)
            })
            .collect();
        let pitch = size * LEADING * zoom;
        let separation = (lines.len() - 1) as f32 * pitch;
        let first = (height as f32 + cap - separation) * 0.5 + drop * base;
        let extra = (zoom - 1.) * cap * 0.5;
        if self.sub.plate {
            let (px, py) = self.plate_padding(w);
            let half = lines.iter().map(|l| l.plate_width).fold(0., f32::max) * 0.5 + px;
            let (x0, x1) = (center - half, center + half);
            let (y0, y1) = (
                first - cap - extra - py,
                first + separation + extra + (-desc).min(base * 0.25) * zoom + py,
            );
            let radius = (self.sub.radius as f32 * w as f32 / 1080.)
                .min(0.499 * (x1 - x0).min(y1 - y0))
                .max(0.);
            let [r, g, b] = paint::color(&self.sub.plate_color);
            let opacity = (2.55 * self.sub.plate_alpha.min(100) as f32 * alpha).round() as u8;
            paint::fill_rounded(&mut image, x0, y0, x1, y1, radius, Rgba([r, g, b, opacity]));
        }
        let accent = paint::color(&self.sub.hi);
        for (row, line) in lines.iter().enumerate() {
            let left = center - line.width * 0.5;
            let baseline = first + pitch * row as f32;
            for run in line.runs.iter().filter(|r| !r.text.is_empty()) {
                let x = left + run.x;
                let y = baseline + if run.active { extra } else { 0. };
                let stroke = (run.size / 11.).max(1.) as usize;
                if !self.sub.plate {
                    let off = (run.size / 14.).max(1.);
                    let shadow = TextStyle {
                        fill: [0, 0, 0],
                        stroke: Some(([0, 0, 0], stroke)),
                        alpha: 0.47 * alpha,
                    };
                    paint::draw(
                        &mut image,
                        font,
                        run.size,
                        run.text,
                        x + off,
                        y + off * 2.,
                        &shadow,
                    );
                }
                let style = TextStyle {
                    fill: if run.active { accent } else { fill },
                    stroke: Some((dark, stroke)),
                    alpha,
                };
                paint::draw(&mut image, font, run.size, run.text, x, y, &style);
            }
        }
        image
    }
}

/// Byte bounds on this line for the cue's global word. A single span avoids
/// measuring every preceding prefix separately on long karaoke lines.
fn highlight(
    line: &str,
    current: usize,
    prior: usize,
    words: usize,
    karaoke: bool,
) -> Option<std::ops::Range<usize>> {
    let relative = current.checked_sub(prior)?;
    if relative >= words {
        return karaoke.then_some(0..line.len());
    }
    let mut offset = 0;
    let mut index = 0;
    for segment in line.split_inclusive(char::is_whitespace) {
        let word = segment.trim_end();
        if !word.is_empty() {
            if index == relative {
                let start = if karaoke { 0 } else { offset };
                return Some(start..offset + word.len());
            }
            index += 1;
        }
        offset += segment.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn word_offsets_continue_after_line_breaks_and_multiple_spaces() {
        let line = "Два   слова";
        assert_eq!(&line[highlight(line, 3, 2, 2, false).unwrap()], "слова");
        assert_eq!(&line[highlight(line, 3, 2, 2, true).unwrap()], line);
        assert!(highlight(line, 1, 2, 2, true).is_none());
        assert_eq!(highlight(line, 4, 2, 2, true), Some(0..line.len()));
        assert!(highlight(line, 4, 2, 2, false).is_none());
    }

    fn small_frame() -> Option<(Edit, std::sync::Arc<FontVec>)> {
        let font = paint::available().into_iter().next()?;
        let mut e = Edit {
            size: (480, 270),
            mode: "frame".into(),
            ..Default::default()
        };
        e.sub.font = font.to_string();
        e.sub.size = 72.;
        e.sub.upper = false;
        e.sub.plate = true;
        let f = paint::font(&e.sub.font)?;
        Some((e, f))
    }

    #[test]
    fn large_word_keeps_both_neighbors_and_the_plate_still() {
        let Some((mut e, font)) = small_frame() else {
            return;
        };
        e.sub.anim = "Слово крупнее".into();
        e.sub.size = 46.;
        let text = "Я путешественник и поэт";
        let plan = e.caption_plan(&font, text, 480).unwrap();
        assert_eq!(plan.rows.len(), 1);
        let line = |word| PaintLine::new(&plan.rows[0], &font, plan.size, WORD_ZOOM, false, word, -1);
        let middle = line(1);
        let [before, active, after] = &middle.runs;
        assert_eq!(
            (before.text, active.text, after.text),
            ("Я ", "путешественник", " и поэт")
        );
        assert!(active.size > before.size);
        assert!(after.x >= active.x + paint::width(&font, active.size, active.text));
        for w in 0..4 {
            let draw = line(w);
            assert!((draw.plate_width - middle.plate_width).abs() < 0.1);
            assert!(draw.width <= draw.plate_width);
            assert_eq!(draw.runs.iter().map(|r| r.text).collect::<String>(), text);
        }
    }

    #[test]
    fn long_subtitle_fits_the_crop_and_never_touches_the_edges() {
        let Some((mut e, font)) = small_frame() else {
            return;
        };
        let text = format!("Начало. {} Конец.", "Время пришло. ".repeat(16));
        for anim in ["Караоке", "Слово крупнее", "Пульсирует", "Печатается"]
        {
            e.sub.anim = anim.into();
            let plan = e.caption_plan(&font, &text, 480).unwrap();
            let preview = e.caption_plan(&font, &text, 336).unwrap();
            assert!(
                plan.rows.len() > 1 && plan.size > 6.,
                "{} / {}",
                plan.rows.len(),
                plan.size
            );
            assert!(
                plan.rows
                    .iter()
                    .map(|r| r.text)
                    .eq(preview.rows.iter().map(|r| r.text))
            );
            assert!(
                plan.rows
                    .iter()
                    .flat_map(|r| r.text.split_whitespace())
                    .eq(text.split_whitespace())
            );
            let cue = Phrase {
                translation: None,
                speaker: 0,
                t0: 0.,
                t1: 6.,
                text: text.clone(),
            };
            let mut word = 0;
            for row in &plan.rows {
                assert_eq!(row.first_word, word);
                word += row.text.split_whitespace().count();
            }
            for at in [0.2, 4.5, 5.9] {
                let state = e.sub_state(&cue, Some(at));
                let img = e.paint_caption(&font, &plan, 480, state, cue.speaker);
                let mut visible = 0;
                for (x, y, p) in img.enumerate_pixels() {
                    if p[3] < 30 {
                        continue;
                    }
                    assert!(
                        x > 0 && x + 1 < img.width() && y > 0 && y + 1 < img.height(),
                        "{anim} {x},{y}"
                    );
                    visible += 1;
                }
                assert!(visible > 0);
            }
        }
    }

    #[test]
    fn speaker_color_changes_actual_pixels_and_preserves_old_projects() {
        let old = r#"{"t0":0.0,"t1":4.0,"text":"Hello"}"#;
        let mut cue: Phrase = serde_json::from_str(old).unwrap();
        assert_eq!(cue.speaker, 0);
        assert_eq!(serde_json::to_string(&cue).unwrap(), old);
        let Some((mut edit, _)) = small_frame() else { return };
        let state = edit.sub_state(&cue, None);
        let plain = edit.sub_image(&cue, 720, state);
        cue.speaker = 1;
        assert_eq!(edit.sub_image(&cue, 720, state), plain);
        edit.speaker_colors = true;
        let mut seen = std::collections::HashSet::new();
        for n in 1..=crate::subs::speakers::MAX {
            cue.speaker = n;
            let fill = paint::color(edit.caption_color(n));
            assert!(seen.insert(fill));
            let img = edit.sub_image(&cue, 720, state);
            assert!(img.pixels().any(|px| px[3] > 200 && px.0[..3] == fill));
        }
        edit.subs = vec![cue.clone()];
        let mut copy: Edit = serde_json::from_str(&serde_json::to_string(&edit).unwrap()).unwrap();
        assert!(copy.speaker_colors);
        copy.speaker_colors = false;
        assert_eq!(copy.subs, vec![cue.clone()]);
        assert_eq!(copy.sub_image(&cue,720,state), plain);
        copy.speaker_colors = true;
        cue.speaker = u8::MAX;
        assert_eq!(copy.sub_image(&cue,720,state), plain);
    }

    #[test]
    fn wraps_one_long_word_without_changing_graphemes_or_timing() {
        let Some((e, font)) = small_frame() else { return };
        let text = "е\u{301}".repeat(249);
        let plan = e.caption_plan(&font, &text, 480).unwrap();
        assert!(plan.rows.len() > 1);
        assert_eq!(plan.rows.iter().map(|row| row.text).collect::<String>(), text);
        let mut cursor = 0;
        for row in &plan.rows {
            assert_eq!(row.first_word, 0);
            assert!(row.text.starts_with('е') && row.text.ends_with('\u{301}'));
            assert_eq!(row.visible(cursor), "");
            cursor += row.text.chars().count() as i32;
            assert_eq!(row.visible(cursor), row.text);
        }
        assert!(e.caption_plan(&font, &"Н".repeat(32_000), 480).is_none());
    }

    #[test]
    fn caption_translation_small_frame_keeps_both_rows_and_imported_line_breaks() {
        let Some((mut e, font)) = small_frame() else { return };
        e.size = (320, 180);
        e.caption_language = "en".into();
        e.caption_mode = CaptionMode::Both;
        e.sub.plate = false;
        e.sub.size = 14.;
        for (original, lines) in [("A", 2), ("A\nB", 3)] {
            e.subs = vec![Phrase {
                t0: 0., t1: 2., speaker: 0, text: original.into(),
                translation: Some(crate::subs::Translation {
                    source: original.into(), text: "OK".into(), language: "en".into(), manual: false,
                }),
            }];
            let cue = &e.subs[0];
            let text = e.sub_text(cue);
            for anim in ["Без анимации", "Слово крупнее"] {
                e.sub.anim = anim.into();
                for width in [320, 1080] {
                    let plan = e.caption_plan(&font, &text, width)
                        .unwrap_or_else(|| panic!("{lines} rows missing at {width}px, {anim}"));
                    assert_eq!(plan.rows.len(), lines);
                    let image = e.sub_image(cue, width, e.sub_state(cue, Some(1.)));
                    let mut bands = vec![0; lines];
                    for (_, y, pixel) in image.enumerate_pixels() {
                        if pixel[3] > 160 {
                            assert!(y > 0 && y + 1 < image.height(), "{lines} rows clipped at {width}px, {anim}");
                            bands[(y as usize * lines) / image.height() as usize] += 1;
                        }
                    }
                    assert!(bands.iter().all(|n| *n > 0), "{width} {anim} {bands:?}");
                }
            }
        }
    }

    #[test]
    fn caption_translation_preview_and_export_animate_both_languages_together() {
        let Some((mut e, font)) = small_frame() else { return };
        e.caption_language = "en".into();
        e.caption_mode = CaptionMode::Both;
        e.sub.plate = false;
        e.sub.hi = "#FF0044".into();
        let p = Phrase {
            t0: 0., t1: 3., speaker: 0, text: "AAAA".into(),
            translation: Some(crate::subs::Translation {
                source: "AAAA".into(), text: "BB CC".into(), language: "en".into(), manual: false,
            }),
        };
        let text = e.sub_text(&p);
        assert_eq!(text, "AAAA\nBB CC");
        for animation in ["Печатается", "Караоке", "Слово крупнее"] {
            e.sub.anim = animation.into();
            let plan = e.caption_plan(&font, &text, 480).unwrap();
            assert_eq!(plan.rows.len(), 2);
            let state = e.sub_state(&p, Some(0.11));
            let preview = e.sub_image(&p, 480, state);
            let export = e.paint_caption(&font, &plan, 480, state, p.speaker);
            assert_eq!(preview, export);
            let mut rows = [0usize; 2];
            for (_, y, pixel) in preview.enumerate_pixels() {
                if pixel[3] > 160 && (animation == "Печатается" || pixel[0] > 180 && pixel[1] < 80) {
                    rows[usize::from(y >= preview.height() / 2)] += 1;
                }
            }
            assert!(rows.iter().all(|n| *n > 0), "{animation} {rows:?}");
            // The original has one word. Advancing the translation alone must
            // invalidate the exported frame and the preview texture.
            if animation != "Печатается" {
                assert_ne!(state.key(), e.sub_state(&p, Some(2.4)).key());
            }
        }
    }

    #[test]
    fn two_lines_have_separate_baselines_and_a_single_typing_cursor() {
        let mut edit = Edit::default();
        let Some(font) = paint::available().into_iter().next() else {
            return;
        };
        edit.sub.font = font.to_string();
        edit.sub.plate = false;
        edit.sub.size = 72.;
        edit.sub.upper = false;
        let p = Phrase {
            translation: None,
            speaker: 0,
            t0: 0.,
            t1: 3.,
            text: "AA\nAA".into(),
        };
        let mut state = edit.sub_state(&p, None);
        state.word = -1;
        let both = edit.sub_image(&p, 1080, state);
        let bands = |im: &RgbaImage| {
            let mut counts = [0usize, 0];
            for (_, y, p) in im.enumerate_pixels() {
                if p[3] > 160 {
                    counts[usize::from(y >= im.height() / 2)] += 1;
                }
            }
            counts
        };
        let [top, bottom] = bands(&both);
        assert!(top > 100 && bottom > 100, "top={top} bottom={bottom}");
        state.chars = 3;
        let upper = edit.sub_image(&p, 1080, state);
        assert_eq!(bands(&upper)[0], top);
        assert_eq!(bands(&upper)[1], 0);
    }
}
