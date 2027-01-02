//! Общая раскладка надписей в пикселях готового кадра для редактора и экспорта.
use super::{Text, TextSt};
use crate::paint::{self, TextStyle};
use ab_glyph::{Font, FontVec, ScaleFont};
use image::RgbaImage;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

fn margin(side: u32) -> u32 {
    (side as f32 * 0.03).round() as u32
}

struct Letter<'a> {
    text: &'a str,
    advance: f32,
    kern: f32,
}

impl Letter<'_> {
    fn space(&self) -> bool {
        !matches!(self.text, "\u{a0}" | "\u{202f}") && self.text.chars().all(char::is_whitespace)
    }

    fn newline(&self) -> bool {
        matches!(self.text, "\n" | "\r" | "\r\n")
    }
}

// Измеряем один раз. При подборе кегля не строим маски для каждой пробной строки.
fn measure<'a>(f: &FontVec, text: &'a str) -> Vec<Letter<'a>> {
    let font = f.as_scaled(1.);
    let mut prev = None;
    text.graphemes(true).map(|g| {
        let id = font.glyph_id(g.chars().next().unwrap());
        let kern = prev.map_or(0., |p| font.kern(p, id));
        prev = g.chars().next_back().map(|ch| font.glyph_id(ch));
        Letter { text: g, advance: paint::width(f, 1., g), kern }
    }).collect()
}

#[derive(Clone, Debug)]
struct Line {
    span: Range<usize>,
    width: f32,
}

fn wrap(letters: &[Letter<'_>], limit: f32, max_lines: usize) -> Option<Vec<Line>> {
    let mut lines = Vec::new();
    let mut start = 0;
    while start < letters.len() {
        let first = &letters[start];
        if first.space() && !first.newline() {
            start += 1;
            continue;
        }
        if lines.len() == max_lines { return None; }
        let mut line = Line { span: start..start, width: 0. };
        let mut split = None;
        let mut inside_word = None;
        let mut word = start;
        let mut width = 0.;
        let mut i = start;
        while let Some(c) = letters.get(i) {
            if c.newline() { i += 1; break; }
            if c.space() {
                // Не оставляем одиночный предлог в конце строки.
                if i > word && (i - word > 1 || split.is_none()) {
                    split = Some(line.clone());
                }
                word = i + 1;
            }
            // В длинном идентификаторе сначала пробуем границы слов и групп цифр.
            if i > word {
                let left = letters[i - 1].text.chars().next().unwrap();
                let right = c.text.chars().next().unwrap();
                if (left.is_lowercase() && right.is_uppercase()) || (left.is_numeric() != right.is_numeric()) {
                    inside_word = Some(line.clone());
                }
            }
            width += c.advance + if i > start { c.kern } else { 0. };
            if !c.space() && width > limit && i > start {
                if let Some(before_word) = split.or(inside_word) {
                    line = before_word;
                    i = line.span.end;
                }
                break;
            }
            i += 1;
            if !c.space() {
                line = Line { span: start..i, width };
            }
        }
        lines.push(line);
        start = i;
    }
    Some(lines)
}

struct Layout {
    lines: Vec<Line>,
    size: f32,
    pad: f32,
    step: f32,
}

// Ширина набора — шаг пера. У курсива и диакритики контур выступает за этот шаг.
// Максимум берём по всей строке, включая ещё скрытые буквы при печати.
fn overhang(f: &FontVec, text: &str) -> f32 {
    let font = f.as_scaled(1.);
    let mut seen = std::collections::HashSet::new();
    let mut extra = 0.0_f32;
    for id in text.chars().map(|ch| font.glyph_id(ch)) {
        if !seen.insert(id) { continue; }
        let Some(ink) = f.outline(id) else { continue };
        let b = ink.bounds;
        let k = font.h_scale_factor();
        extra = extra.max(-b.min.x * k).max(b.max.x * k - font.h_advance(id))
            .max(b.min.y * k - font.ascent()).max(font.descent() - b.max.y * k);
    }
    extra
}

fn layout(letters: &[Letter<'_>], requested: f32, w: u32, h: u32, extra: f32) -> Option<Layout> {
    let width = (w - 2 * margin(w)) as f32;
    let height = (h - 2 * margin(h)) as f32;
    let pad = |s: f32| {
        let stroke = (s / 14.).floor().max(1.);
        ((s * 0.10).ceil() + 4.).max((s * extra).ceil() + stroke + 2.)
    };
    let available = |s: f32| ((width - 2. * pad(s)).max(1.)) / s;
    let longest = letters.split(Letter::space).map(|word| {
        word.iter().enumerate().map(|(i,c)| c.advance + if i > 0 { c.kern } else { 0. }).sum::<f32>()
    }).fold(0., f32::max);

    // Для очень длинного текста ограничиваем высоту блока, а не количество символов.
    // Длинное слово, которому чуть-чуть не хватает ширины, лучше оставить целиком.
    let max_height = height.min((requested * 3.4 + 2. * pad(requested)).max(height * 0.5));
    let fit = |size: f32| {
        let limit = available(size);
        if longest > limit && longest <= available(requested) * 1.35 { return None; }
        let rows = ((max_height - 2. * pad(size) + size * 0.1) / (size * 1.1)).floor().max(0.) as usize;
        wrap(letters, limit, rows)
    };
    let (size, mut lines) = if let Some(lines) = fit(requested) {
        (requested, lines)
    } else {
        let (mut lo, mut hi) = (0., requested);
        let mut found = None;
        for _ in 0..15 {
            let mid = (lo + hi) / 2.;
            if let Some(lines) = fit(mid) {
                found = Some(lines);
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo, found?)
    };
    // Уравновешиваем строки, не добавляя новых и не разрывая обычные слова.
    let mut hi = available(size);
    if (2..=8).contains(&lines.len()) && longest < hi {
        let mut lo = longest;
        for _ in 0..9 {
            let mid = (lo + hi) / 2.;
            if let Some(balanced) = wrap(letters, mid, lines.len()) {
                lines = balanced;
                hi = mid;
            } else {
                lo = mid;
            }
        }
    }
    Some(Layout { lines, size, pad: pad(size), step: size * 1.1 })
}

impl Layout {
    fn width(&self) -> f32 {
        self.lines.iter().map(|l| l.width * self.size).fold(0., f32::max)
    }

    fn dimensions(&self) -> (u32, u32) {
        let height = self.size + self.lines.len().saturating_sub(1) as f32 * self.step;
        ((self.width() + 2. * self.pad).ceil() as u32, (height + 2. * self.pad).ceil() as u32)
    }
}

impl Text {
    /// Не сдвигаем уже поставленные вручную надписи. Выбираем ближайший свободный
    /// промежуток по высоте только в момент добавления нового текста.
    pub fn avoid_overlap(&mut self, others: &[Text], frame: (u32, u32)) {
        let overlaps = |t: &Text| t.at < self.at + self.length.unwrap_or(f64::INFINITY)
            && self.at < t.at + t.length.unwrap_or(f64::INFINITY);
        if !others.iter().any(overlaps) { return; }
        let bounds = |t: &Text| {
            let font = paint::font(&t.font)?;
            let letters = measure(&font, &t.text);
            let block = t.layout(&font, &letters, frame)?;
            Some(t.placement(frame, block.dimensions(), TextSt::REST))
        };
        let Some((x,y,w,h)) = bounds(self) else { return };
        let gap = (frame.1 as f64 * 0.01).ceil() as i64;
        let mut occupied: Vec<_> = others.iter().filter(|t| overlaps(t)).filter_map(bounds)
            .filter(|&(u,_,s,_)| u < x + w as i64 && x < u + s as i64)
            .map(|(_,v,_,height)| (v - gap, v + height as i64 + gap)).collect();
        occupied.sort_unstable();
        let m = margin(frame.1) as i64;
        let end = frame.1 as i64 - m;
        let mut top = m;
        let mut best = None;
        for (start, bottom) in occupied.into_iter().chain([(end, end)]) {
            if top + h as i64 <= start {
                let candidate = y.clamp(top, start - h as i64);
                if candidate == y { return; }
                if best.is_none_or(|old| y.abs_diff(candidate) < y.abs_diff(old)) {
                    best = Some(candidate);
                }
            }
            top = top.max(bottom);
        }
        if let Some(target) = best {
            self.y = (target as f64 + h as f64 * 0.5) / frame.1 as f64;
        }
    }

    fn layout(&self, f: &FontVec, letters: &[Letter<'_>], (w,h): (u32,u32)) -> Option<Layout> {
        let requested = (self.size * w as f32 / 1080.).max(6.);
        layout(letters, requested, w.max(32), h.max(32), overhang(f, &self.text))
    }

    /// Невидимые при печати буквы участвуют в раскладке. Строки не прыгают.
    pub fn image(&self, ow: u32, oh: u32, chars: i32) -> Option<RgbaImage> {
        let f = paint::font(&self.font)?;
        let letters = measure(&f, &self.text);
        let block = self.layout(&f, &letters, (ow,oh))?;
        let (w,h) = block.dimensions();
        let width = block.width();
        let Layout { lines, size, pad, step } = block;
        let (asc, _) = paint::vmetrics(&f, size);
        let mut image = RgbaImage::new(w, h);
        let fill = paint::color(&self.color);
        let stroke = if fill == [0, 0, 0] { [255; 3] } else { [0; 3] };
        let style = TextStyle { fill, stroke: Some((stroke, (size / 14.).max(1.) as usize)), alpha: 1. };
        for (i, line) in lines.iter().enumerate() {
            let end = line.span.end.min(chars as usize);
            if end <= line.span.start { continue; }
            let shown: String = letters[line.span.start..end].iter().map(|c| c.text).collect();
            let x = pad + (width - line.width * size) * 0.5;
            let y = pad + asc + i as f32 * step;
            paint::draw_padded(&mut image, &f, size, &shown, x, y, &style, pad as i32);
        }
        Some(image)
    }

    /// Прямоугольник слоя с полями и анимацией в пикселях готового кадра.
    pub fn placement(&self, frame: (u32, u32), image: (u32, u32), st: TextSt) -> (i64, i64, u32, u32) {
        let (ow, oh) = frame;
        let (iw, ih) = image;
        // Оставляем запас для увеличения, чтобы анимация не замирала у края.
        let peak = if matches!(self.anim.as_str(), "Выскакивает" | "Пульсирует") { 1.09 } else { 1. };
        let scale = st.scale * 1.0_f32.min((ow - 2 * margin(ow)) as f32 / (iw as f32 * peak))
            .min((oh - 2 * margin(oh)) as f32 / (ih as f32 * peak));
        let axis = |side: u32, original: u32, center: f64, shift: f32| {
            let inset = margin(side);
            let len = ((original as f32 * scale).round() as u32).clamp(1, side - 2 * inset);
            let lo = inset as f64;
            let hi = (side - inset - len) as f64;
            let rest = (center * side as f64 - len as f64 / 2.).clamp(lo, hi);
            // Выезд идёт из-за края к уже вписанному положению. Дрожь остаётся внутри.
            let pos = (rest + shift as f64 * side as f64).round();
            let pos = if self.anim == "Дрожит" && !self.out.starts_with("Уезжает") { pos.clamp(lo, hi) } else { pos };
            (pos as i64, len)
        };
        let (x, w) = axis(ow, iw, self.x, st.dx);
        let (y, h) = axis(oh, ih, self.y, st.dy);
        (x, y, w, h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{Edit, TEXT_ANIMS};

    const TITLE: &str = "Вторая надпись с длинным названием";

    fn title() -> Text {
        Text {
            chat: None,
            text: TITLE.into(), font: "Impact".into(), size: 180., color: "Белый".into(),
            x: 0.5, y: 0.5, anim: TEXT_ANIMS[0].into(), out: "Без анимации".into(), at: 0., length: None,
        }
    }

    fn strings(letters: &[Letter<'_>], layout: &Layout) -> Vec<String> {
        layout.lines.iter().map(|line| {
            letters[line.span.clone()].iter().map(|g| g.text).collect()
        }).collect()
    }

    #[test]
    fn russian_title_wraps_without_orphan_prepositions() {
        let f = paint::font("Impact").unwrap();
        let letters = measure(&f, TITLE);
        let normal = layout(&letters, 80., 1080, 1920, overhang(&f, TITLE)).unwrap();
        let rows = strings(&letters, &normal);
        assert_eq!(normal.size, 80.);
        assert_eq!(rows, ["Вторая надпись", "с длинным названием"]);
        for &(w,h) in &[(1080,1920),(1920,1080),(640,360),(720,720),(1024,180)] {
            let frame = layout(&letters, 180. * w as f32 / 1080., w, h, overhang(&f, TITLE)).unwrap();
            let rows = strings(&letters, &frame);
            assert_eq!(rows.join(" "), TITLE);
            assert!(rows.iter().all(|l| !l.ends_with(" с")));
        }
    }

    #[test]
    fn unbroken_words_and_combining_marks_are_preserved() {
        let f = paint::font("Impact").unwrap();
        let word = "Длинныи\u{306}АдресБезПробелов2026".repeat(12);
        let letters = measure(&f, &word);
        let fitted = layout(&letters, 180., 1080, 1920, overhang(&f, &word)).unwrap();
        assert!(fitted.size < 180.);
        let rows = strings(&letters, &fitted);
        assert!(rows.len() > 1);
        assert_eq!(rows.concat(), word);
        assert!(rows.iter().all(|s| !s.starts_with('\u{306}')));
        let letters = measure(&f, "Один\r\nДва\nТри");
        assert_eq!(strings(&letters, &layout(&letters, 60., 1080, 1920, 0.).unwrap()), ["Один","Два","Три"]);
    }

    #[test]
    fn long_identifier_preserves_digit_group_when_possible() {
        let f = paint::font("Impact").unwrap();
        let word = "СверхдлиннаяНадписьБезПробелов1234567890";
        let letters = measure(&f, word);
        let block = layout(&letters, 180., 1080, 1920, overhang(&f,word)).unwrap();
        let rows = strings(&letters, &block);
        assert_eq!(rows.concat(), word);
        assert!(rows.last().unwrap().ends_with("1234567890"), "{rows:?}");
    }

    #[test]
    fn italics_keep_full_ink_and_outline_compared_to_oversized_mask() {
        for (file, s) in [("timesi.ttf", "f"), ("ariali.ttf", "У")] {
            let fonts = paint::list();
            let Some(entry) = fonts.iter().find(|e| e.path.ends_with(file)) else { continue };
            let mut t = title();
            t.font.clone_from(&entry.name);
            t.text = s.to_string();
            let f = paint::font(&t.font).unwrap();
            let image = t.image(1080, 1920, -1).unwrap();
            let mut reference = RgbaImage::new(560, 560);
            let sty = TextStyle { fill: [255;3], stroke: Some(([0;3],12)), alpha: 1. };
            let (asc,_) = paint::vmetrics(&f, 180.);
            paint::draw_padded(&mut reference,&f,180.,s,180.,180.+asc,&sty,180);
            let pixels = |im: &RgbaImage| im.pixels().filter(|p| p[3]>0).count();
            assert!(pixels(&reference)>500);
            assert_eq!(pixels(&image), pixels(&reference), "{file}: {s}");
        }
    }

    #[test]
    fn all_corners_include_outline_and_the_whole_layer() {
        let mut t = title();
        let e = Edit::default();
        for (w, h) in [(360,640),(640,360),(512,128)] {
            let im = t.image(w,h,-1).unwrap();
            assert!(im.width() <= w && im.height() <= h);
            let visible = im.pixels().filter(|p| p[3] > 0).count();
            assert!(visible > 200);
            for (x,y) in [(0.,0.), (0.,1.), (1.,0.), (1.,1.)] {
                t.x = x;
                t.y = y;
                let exported = e.text_layer(w,h,&[&t], &[Some(TextSt::REST)]);
                assert_eq!(exported.pixels().filter(|p| p[3] > 0).count(), visible);
                assert!(exported.enumerate_pixels().all(|(i,j,p)| p[3] == 0 ||
                    (i >= margin(w) && i < w-margin(w) && j >= margin(h) && j < h-margin(h))));
            }
            assert_eq!(t.size, 180.);
        }
    }

    #[test]
    fn typewriter_keeps_the_final_layout_and_finishes_on_short_tracks() {
        let mut t = title();
        t.anim = "Печатается".into();
        let complete = t.image(480, 270, -1).unwrap();
        for count in [0, 3, 10, 17, 26] {
            let part = t.image(480, 270, count).unwrap();
            assert_eq!(part.dimensions(), complete.dimensions());
            assert!(part.pixels().zip(complete.pixels()).all(|(a,b)| a[3] <= b[3]));
        }
        for duration in [0.03, 0.1, 0.5, 1., 3.] {
            assert_eq!(t.state((duration - 1.0_f64 / 30.).max(0.), duration), Some(TextSt::REST));
        }
    }

    #[test]
    fn new_caption_can_move_without_changing_existing_ones() {
        let mut a = title();
        a.y = 0.18;
        let mut b = a.clone();
        b.y = 0.28;
        b.avoid_overlap(std::slice::from_ref(&a), (1080,1920));
        assert!(b.y > 0.55);
        assert_eq!(a.y, 0.18);
        a.length = Some(2.);
        b.at = 2.;
        b.y = 0.28;
        b.avoid_overlap(&[a], (1080,1920));
        assert_eq!(b.y, 0.28);
    }

    #[test]
    fn animation_bounds_and_intentional_entrance() {
        let mut t = title();
        t.x = 0.;
        t.y = 1.;
        for anim in TEXT_ANIMS {
            t.anim = anim.to_string();
            for frame in 0..50 {
                let st = t.state(frame as f64 / 30., 3.).unwrap();
                let (x,y,w,h) = t.placement((1080,1920), (1016,700), st);
                if frame < 14 && matches!(*anim,"Выезжает снизу"|"Падает сверху"|"Выезжает сбоку") {
                    continue;
                }
                assert!(x >= 32 && y >= 58 && x+w as i64 <= 1048 && y+h as i64 <= 1862, "{anim}");
            }
        }
        t.anim = "Выезжает сбоку".into();
        let start = t.state(0.1, 2.).unwrap();
        let pos = |st| t.placement((1080,1920),(1016,700),st).0;
        assert!(pos(start) < pos(TextSt::REST));
    }
}
