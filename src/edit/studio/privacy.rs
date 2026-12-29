//! OCR is local and transient. Save geometry, timing and category only.
//! Do not add a Debug implementation for OCR text or recognized words.
use super::{
    Edit, Rect4, Result, Work, area, between, center, check, clip_bounds, intersection,
    models::Apartment, pipe::Decoder, rect_valid, union,
};
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
};

mod grouped;
mod qr;

pub(crate) const WARNING: &str = "Автоматическое распознавание может пропускать личные данные и ошибочно скрывать другие области. Перед публикацией обязательно проверьте результат самостоятельно";
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub(crate) enum Style {
    #[default]
    Blur,
    Mosaic,
    Fill,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) enum Kind {
    Phone,
    Email,
    Bank,
    Ip,
    Qr,
    Notice,
    Phrase,
    Manual,
}
pub(crate) const CATEGORIES: &[Kind] = &[
    Kind::Phone,
    Kind::Email,
    Kind::Bank,
    Kind::Ip,
    Kind::Qr,
    Kind::Notice,
    Kind::Phrase,
];
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Phone => crate::t("Телефон"),
            Self::Email => crate::t("Электронная почта"),
            Self::Bank => crate::t("Банковские реквизиты"),
            Self::Ip => crate::t("IP-адрес"),
            Self::Qr => crate::t("QR-код"),
            Self::Notice => crate::t("Уведомление"),
            Self::Phrase => crate::t("Слова и фразы"),
            Self::Manual => crate::t("Своя маска"),
        }
    }
}
#[derive(Clone)]
pub(crate) struct Options {
    pub enabled: [bool; 7],
    pub custom: String,
    pub sensitivity: u8,
    pub pad: f64,
    pub before: f64,
    pub after: f64,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            enabled: [true, true, true, true, true, true, false],
            custom: String::new(),
            sensitivity: 65,
            pad: 12.,
            before: 0.35,
            after: 0.55,
        }
    }
}
impl Options {
    fn on(&self, kind: Kind) -> bool {
        self.enabled.get(kind as usize).copied().unwrap_or(false)
    }
    pub fn has_text(&self) -> bool {
        CATEGORIES.iter().any(|k| *k != Kind::Qr && self.on(*k))
    }
    fn hz(&self) -> usize {
        match self.sensitivity {
            0..=29 => 2,
            30..=69 => 4,
            70..=89 => 6,
            _ => 10,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Shield {
    pub style: Style,
    pub strength: f64,
    pub areas: Vec<Area>,
}
impl Default for Shield {
    fn default() -> Self {
        Self {
            style: Style::Blur,
            strength: 94.,
            areas: Vec::new(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Area {
    pub kind: Kind,
    pub from: f64,
    pub to: f64,
    pub points: Vec<(f64, Rect4)>,
    pub edited: bool,
    // These are output coordinates. Only keep a digest of the mapping, never
    // OCR text, recognized values or the user's search terms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
}
impl Area {
    pub fn custom(rect: Rect4, from: f64, to: f64) -> Self {
        Self {
            kind: Kind::Manual,
            from,
            to,
            points: vec![(from, rect)],
            edited: true,
            layout: None,
        }
    }
    pub fn rect(&self, at: f64) -> Option<Rect4> {
        let i = self.points.partition_point(|(t, _)| *t <= at);
        let &(a, r) = self.points.get(i.saturating_sub(1))?;
        let r = if let Some(&(b, s)) = self.points.get(i).filter(|(b, _)| *b > a) {
            between(r, s, (at - a) / (b - a))
        } else {
            r
        };
        rect_valid(r).then_some(r)
    }
    pub fn active(&self, at: f64) -> Option<Rect4> {
        if at < self.from || at >= self.to {
            None
        } else {
            self.rect(at)
        }
    }
    pub fn adjust(&mut self, at: f64, dst: Rect4) {
        let Some(old) = self.rect(at).filter(|_| rect_valid(dst)) else {
            return;
        };
        for (_, r) in &mut self.points {
            let original = *r;
            for k in 0..4 {
                let i = k % 2;
                r[k] = (dst[i] + (r[k] - old[i]) * (dst[i + 2] - dst[i]) / (old[i + 2] - old[i]))
                    .clamp(0., 1.);
            }
            if !rect_valid(*r) {
                *r = original
            }
        }
        self.edited = true;
    }
    fn join(&mut self, other: Self) {
        if self.layout != other.layout {
            self.layout = None;
        }
        // A union protects both masks when their intervals overlap. Add an
        // explicit knot before and after the overlap for moving regions.
        let mut times: Vec<_> = self
            .points
            .iter()
            .chain(&other.points)
            .map(|p| p.0)
            .collect();
        times.extend([self.from, self.to, other.from, other.to]);
        times.sort_by(f64::total_cmp);
        times.dedup();
        let points = times
            .into_iter()
            .filter_map(|time| {
                let (a, b) = (self.rect(time), other.rect(time));
                let bounds = match (a, b) {
                    (Some(x), Some(y))
                        if time >= self.from.max(other.from) && time <= self.to.min(other.to) =>
                    {
                        union(x, y)
                    }
                    (Some(x), _) if time >= self.from && time <= self.to => x,
                    (_, Some(y)) => y,
                    _ => a?,
                };
                Some((time, bounds))
            })
            .collect();
        self.points = points;
        self.from = self.from.min(other.from);
        self.to = self.to.max(other.to);
        self.edited = true;
    }
}
impl Edit {
    /// Capture the geometry actually used by Scene::new. A scene can have
    /// unsaved edits in self.rects, and seeking alone must not change the key.
    pub(crate) fn privacy_layout(&self) -> String {
        use sha2::{Digest, Sha256};
        let frames = if self.scenes.is_empty() {
            &self.rects[..]
        } else {
            &[]
        };
        let scenes: Vec<_> = self
            .scenes
            .iter()
            .enumerate()
            .map(|(i, s)| {
                (
                    s.at,
                    if i == self.scene && self.mode == "split" {
                        &self.rects
                    } else {
                        &s.rects
                    },
                    s.camera_tween,
                )
            })
            .collect();
        let (mode,shape,crop,x,placements,center)=self.stable_framing();
        let geometry = (
            (
                &self.path,
                &self.reel,
                self.size,
                mode,
                shape,
                crop,
                x,
                placements,
                center,
            ),
            (
                frames,
                scenes,
                self.sdvg,
                self.sdvg_top,
                self.sdvg_h,
                self.sdvg_pan,
                &self.stock,
                self.stock_size,
            ),
            self.studio.fingerprint(true),
        );
        // All of the above geometry consists of serializable primitive fields.
        let mut bytes = serde_json::to_vec(&geometry).unwrap_or_default();
        if !self.stable_edges().blurred() { bytes.extend_from_slice(b"/black-edges"); }
        if self.portrait_canvas() && self.scenes.iter().any(|shot|shot.framing.is_some()) {
            let current=self.framing();
            let layouts:Vec<_>=self.scenes.iter().enumerate().map(|(i,shot)| {
                if i==self.scene {Some(&current)} else {shot.framing.as_ref()}
            }).collect();
            bytes.extend(serde_json::to_vec(&layouts).unwrap_or_default());
        }
        format!("v1:{:x}", Sha256::digest(bytes))
    }

    pub(crate) fn privacy_needs_review(&self) -> bool {
        let areas = &self.studio.privacy.areas;
        if areas.is_empty() {
            return false;
        }
        let layout = std::cell::OnceCell::new();
        areas.iter().any(|a| {
            a.from < self.b
                && a.to > self.a
                && a.layout.as_ref() != Some(layout.get_or_init(|| self.privacy_layout()))
        })
    }

    pub(crate) fn confirm_private_mask(&mut self, index: usize) {
        let key = self.privacy_layout();
        if let Some(area) = self.studio.privacy.areas.get_mut(index) {
            area.layout = Some(key);
        }
    }
}

impl Shield {
    pub fn merge_next(&mut self, index: usize) -> bool {
        if index.saturating_add(1) >= self.areas.len() {
            return false;
        }
        let other = self.areas.remove(index + 1);
        self.areas[index].join(other);
        true
    }
    pub fn replace_range(&mut self, from: f64, to: f64, mut incoming: Vec<Area>) {
        let mut saved = Vec::new();
        for mut a in std::mem::take(&mut self.areas) {
            if a.edited || a.to <= from || a.from >= to {
                saved.push(a);
                continue;
            }
            if a.from < from {
                let mut head = a.clone();
                head.to = from;
                saved.push(head);
            }
            if a.to > to {
                a.from = to;
                saved.push(a);
            }
        }
        saved.append(&mut incoming);
        saved.sort_by(|a, b| a.from.total_cmp(&b.from));
        self.areas = saved;
    }
}

fn classify(line: &str, opts: &Options) -> Option<Kind> {
    use regex::Regex;
    static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)[a-zа-яё0-9._%+\-]+@[a-zа-яё0-9\-]+(?:[.][a-zа-яё0-9\-]+)+").unwrap()
    });
    static ACCOUNT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:\b[A-Z]{2}\d{2}[A-Z0-9]{11,30}\b|(?:\d[ -]?){12,19}\d|(?:бик|сч[её]т|р/с|к/с|swift|iban|bank|card|карта)\s*[:№-]?\s*[\dA-Za-z-]{6,})").unwrap()
    });
    static PHONE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:\+|00)?[0-9(][0-9 ()\-.]{6,22}\d").unwrap());
    static IPV4: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:[0-9]{1,3}\.){3}[0-9]{1,3}\b").unwrap());
    static NOTICE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)уведомлен|новое сообщен|написал[аи]?\b|входящий вызов|пропущенный звонок|new message|incoming call|notification|sent you a message|код подтверждения").unwrap()
    });
    let lower = line.to_lowercase();
    let no_space: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
    if opts.on(Kind::Phrase)
        && opts
            .custom
            .split(['\n', ';', ','])
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .any(|v| no_space.contains(&v.to_lowercase().split_whitespace().collect::<String>()))
    {
        return Some(Kind::Phrase);
    }
    if opts.on(Kind::Email)
        && (EMAIL.is_match(&no_space)
            || (opts.sensitivity > 75 && no_space.contains('@') && no_space.contains('.')))
    {
        return Some(Kind::Email);
    }
    if opts.on(Kind::Ip)
        && (IPV4
            .find_iter(&lower)
            .any(|v| v.as_str().parse::<std::net::Ipv4Addr>().is_ok())
            || lower.split_whitespace().any(|v| {
                v.trim_matches(['[', ']', '(', ')', ','])
                    .parse::<std::net::Ipv6Addr>()
                    .is_ok()
            })
            || IPV4
                .find_iter(&no_space)
                .any(|v| v.as_str().parse::<std::net::Ipv4Addr>().is_ok()))
    {
        return Some(Kind::Ip);
    }
    if opts.on(Kind::Bank) && ACCOUNT.is_match(&lower) {
        return Some(Kind::Bank);
    }
    if opts.on(Kind::Phone)
        && PHONE.find_iter(&lower).any(|hit| {
            let s = hit.as_str();
            let count = s.bytes().filter(u8::is_ascii_digit).count();
            let min = if s.starts_with('+') || opts.sensitivity >= 80 {
                7
            } else if opts.sensitivity < 35 {
                11
            } else {
                10
            };
            (min..=15).contains(&count) && s.matches('.').count() < 3
        })
    {
        return Some(Kind::Phone);
    }
    if opts.on(Kind::Notice) && NOTICE.is_match(&lower) {
        return Some(Kind::Notice);
    }
    None
}

struct Ocr {
    engines: Vec<OcrEngine>,
    _apartment: Apartment,
}
impl Ocr {
    fn open() -> Result<Self> {
        let apartment = Apartment::open()?;
        let mut engines = Vec::new();
        if let Ok(languages) = OcrEngine::AvailableRecognizerLanguages() {
            for language in languages {
                let tag = language
                    .LanguageTag()
                    .unwrap_or_default()
                    .to_string()
                    .to_ascii_lowercase();
                if (tag.starts_with("ru") || tag.starts_with("en"))
                    && let Ok(engine) = OcrEngine::TryCreateFromLanguage(&language)
                {
                    engines.push(engine);
                }
                if engines.len() >= 2 {
                    break;
                }
            }
        }
        if engines.is_empty()
            && let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages()
        {
            engines.push(engine)
        }
        if engines.is_empty() {
            return Err(crate::t("Нет языков для Windows OCR. Установи распознавание текста в настройках языка Windows или выбери только QR-коды.").into());
        }
        Ok(Self {
            engines,
            _apartment: apartment,
        })
    }
    fn read(
        &self,
        gray: &[u8],
        w: usize,
        h: usize,
        opt: &Options,
    ) -> windows::core::Result<Vec<(Kind, Rect4)>> {
        let writer = DataWriter::new()?;
        writer.WriteBytes(gray)?;
        let bmp = SoftwareBitmap::CreateCopyFromBuffer(
            &writer.DetachBuffer()?,
            BitmapPixelFormat::Gray8,
            w as i32,
            h as i32,
        )?;
        let mut hits = Vec::new();
        for engine in &self.engines {
            let result = engine.RecognizeAsync(&bmp)?.get()?;
            for line in result.Lines()? {
                let text = line.Text()?.to_string();
                let Some(kind) = classify(&text, opt) else {
                    continue;
                };
                let mut bounds = None;
                for word in line.Words()? {
                    let r = word.BoundingRect()?;
                    let rect = [
                        r.X as f64 / w as f64,
                        r.Y as f64 / h as f64,
                        (r.X + r.Width) as f64 / w as f64,
                        (r.Y + r.Height) as f64 / h as f64,
                    ]
                    .map(|v| v.clamp(0., 1.));
                    if rect_valid(rect) {
                        bounds = Some(bounds.map_or(rect, |old| union(old, rect)));
                    }
                }
                if let Some(mut r) = bounds {
                    if kind == Kind::Notice {
                        let gap = (r[3] - r[1]).max(0.02);
                        r = [
                            (r[0] - gap * 3.).max(0.),
                            (r[1] - gap * 2.).max(0.),
                            (r[2] + gap * 4.).min(1.),
                            (r[3] + gap * 4.).min(1.),
                        ];
                    }
                    // Multiple OCR languages can see the same line. A
                    // notification may cover another category whose mask
                    // must survive independent review or deletion.
                    if !hits
                        .iter()
                        .any(|&(k, a)| k == kind && intersection(a, r) > area(a).min(area(r)) * 0.7)
                    {
                        hits.push((kind, r));
                    }
                }
            }
        }
        bmp.Close()?;
        if opt.on(Kind::Bank) {
            for candidate in grouped::find(gray, w, h) {
                include_grouped_number(&mut hits, candidate);
            }
        }
        Ok(hits)
    }
}

// OCR sometimes returns only a portion of the number. Preserve the wider
// region and keep other categories independently selectable for review.
fn include_grouped_number(hits: &mut Vec<(Kind, Rect4)>, candidate: Rect4) {
    for (kind, old) in hits.iter_mut() {
        if *kind == Kind::Bank
            && intersection(*old, candidate) > area(*old).min(area(candidate)) * 0.7
        {
            *old = union(*old, candidate);
            return;
        }
    }
    hits.push((Kind::Bank, candidate));
}

fn push_detection(
    out: &mut Vec<Area>,
    kind: Kind,
    r: Rect4,
    at: f64,
    interval: (f64, f64),
    options: &Options,
    fresh: bool,
) {
    let gate = 1. / options.hz() as f64;
    let (from, to) = (
        (at - options.before).max(interval.0),
        (at + gate + options.after).min(interval.1),
    );
    if area(r) < 1e-8 || to <= from {
        return;
    }
    let mut best = None;
    let mut cost = f64::INFINITY;
    if !fresh {
        for (i, area_track) in out.iter().enumerate().rev() {
            if area_track.kind != kind {
                continue;
            }
            let Some(&(t, old)) = area_track.points.last() else {
                continue;
            };
            if t == at || at - t > gate * 2.15 {
                continue;
            }
            let [x, y] = center(old);
            let [u, v] = center(r);
            let jump = (x - u).hypot(y - v);
            let diff = (area(old) / area(r)).ln().abs();
            let next = jump + diff * 0.04;
            if diff < 1.3 && next < cost && (jump < 0.085 || intersection(old, r) > area(r) * 0.25)
            {
                best = Some(i);
                cost = next;
            }
        }
    }
    if let Some(i) = best {
        let track = &mut out[i];
        if track.points.len() >= 2 {
            let n = track.points.len();
            if track.points[n - 1].1 == r && track.points[n - 2].1 == r {
                track.points.pop();
            }
        }
        track.points.push((at, r));
        track.to = to;
    } else {
        out.push(Area {
            kind,
            from,
            to,
            points: vec![(at, r)],
            edited: false,
            layout: None,
        });
    }
}
pub(crate) fn scan(e: &Edit, from: f64, to: f64, opts: &Options, work: &Work) -> Result<Vec<Area>> {
    clip_bounds(e, from, to)?;
    if !opts.enabled.iter().any(|b| *b) {
        return Err(crate::t("Выбери хотя бы одну категорию.").into());
    }
    if opts.on(Kind::Phrase) && opts.custom.trim().is_empty() {
        return Err(crate::t("Введи слова или фразы для поиска.").into());
    }
    let _ai = opts
        .has_text()
        .then(|| crate::performance::acquire_ai(work.stop))
        .transpose()?;
    let engine = if opts.has_text() {
        Some(Ocr::open()?)
    } else {
        None
    };
    let (sw, sh) = e.size;
    let cap = if opts.sensitivity >= 75 { 2560. } else { 1920. };
    let k = (cap / sw.max(sh).max(1) as f64).min(2.);
    let (w, h) = (
        ((sw as f64 * k).round() as usize).max(8),
        ((sh as f64 * k).round() as usize).max(8),
    );
    let hz = opts.hz();
    let mut decoder = Decoder::analysis(&e.path, from, to - from, hz, w, h, "")?;
    let total = ((to - from) * hz as f64 - 1e-8).ceil().max(1.) as usize;
    let mut n = 0;
    let mut out = Vec::new();
    let mut prev = Vec::new();
    let mut hits = Vec::new();
    let mut scene = e.scene_at(from);
    while let Some(rgb) = decoder.next(work.stop)? {
        if n >= total {
            break;
        }
        if engine.is_some() {
            crate::store::require_neural()?;
        }
        let at = from + n as f64 / hz as f64;
        let now = e.scene_at(at);
        let fresh = !e.same_camera_shot(scene, now);
        scene = now;
        let gray: Vec<u8> = rgb
            .chunks_exact(3)
            .map(|p| ((77 * p[0] as u16 + 150 * p[1] as u16 + 29 * p[2] as u16) >> 8) as u8)
            .collect();
        if gray != prev {
            hits.clear();
            if let Some(engine) = &engine {
                hits = engine.read(&gray, w, h, opts).map_err(|e| {
                    crate::tf!(
                        "Windows OCR не прочитала кадр ({:?}). Проверь языковые пакеты.",
                        e.code()
                    )
                })?;
            }
            check(work.stop)?;
            if opts.on(Kind::Qr) {
                hits.extend(qr::find(&gray, w, h).into_iter().map(|r| (Kind::Qr, r)))
            }
            prev = gray;
        }
        if !hits.is_empty() {
            let (ow, oh) = e.out_size();
            let layout = super::render::Scene::new(e, at, (ow as usize, oh as usize), true);
            for &(kind, r) in &hits {
                for mapped in layout.project(r, opts.pad) {
                    push_detection(&mut out, kind, mapped, at, (from, to), opts, fresh);
                }
            }
        }
        n += 1;
        work.progress(crate::t("Личные данные"), n, total)?;
    }
    if n == 0 || n + 1 < total {
        return Err(crate::t("Видео оборвалось во время обработки. Проверь границы отрезка.").into());
    }
    if !out.is_empty() {
        let key = e.privacy_layout();
        for area in &mut out {
            area.layout = Some(key.clone());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_number_extends_partial_ocr_without_merging_unrelated_masks() {
        let line = [0.1, 0.3, 0.7, 0.4];
        let other = [0.1, 0.5, 0.7, 0.6];
        let mut hits = vec![(Kind::Notice, line), (Kind::Bank, [0.3, 0.3, 0.7, 0.4])];
        for candidate in [line, other, line] {
            include_grouped_number(&mut hits, candidate);
        }
        assert_eq!(hits, [(Kind::Notice, line), (Kind::Bank, line), (Kind::Bank, other)]);
    }

    #[test]
    fn privacy_layout_roundtrips_and_requires_individual_review() {
        let mut e = Edit {
            a: 0.,
            b: 5.,
            dur: 7.,
            size: (1920, 1080),
            path: "video.mp4".into(),
            crop: Some([0.041, 0.19, 0.43111111111111117, 0.75]),
            ..Default::default()
        };
        let mut mask = Area::custom([0.05, 0.1, 0.22, 0.3], 0.1, 1.6);
        mask.kind = Kind::Qr;
        mask.edited = false;
        e.studio.privacy.areas.push(mask.clone());
        assert!(e.privacy_needs_review()); // Pre-geometry drafts.
        e.confirm_private_mask(0);
        mask.from = 2.;
        mask.to = 3.9;
        e.studio.privacy.areas.push(mask);
        e.confirm_private_mask(1);
        let mut e: Edit = serde_json::from_slice(&serde_json::to_vec(&e).unwrap()).unwrap();
        e.studio.privacy.strength = 18.;
        e.audio_track = Some(2);
        e.active = 1;
        assert!(!e.privacy_needs_review());
        e.center_stack = !e.center_stack;
        assert!(e.privacy_needs_review());
        e.confirm_private_mask(0);
        assert!(e.privacy_needs_review());
        e.b = 1.9;
        assert!(!e.privacy_needs_review());
        e.b = 4.;
        e.confirm_private_mask(1);
        assert!(!e.privacy_needs_review());
        e.crop = None;
        assert!(e.privacy_needs_review());
        e.confirm_private_mask(1);
        assert!(e.studio.privacy.merge_next(0));
        assert!(e.privacy_needs_review());
        e.confirm_private_mask(0);
        e.path = "another.mp4".into();
        assert!(e.privacy_needs_review());
    }

    #[test]
    fn privacy_signature_only_changes_for_actual_scene_edits() {
        use crate::edit::{FrameRect, FrameScene};
        let mut e = Edit::default();
        e.mode = "split".into();
        e.rects = vec![FrameRect {
            placement: None,
            name: "Камера".into(),
            rect: [0., 0., 1., 1.],
            weight: 1.,
            shape: Default::default(),
            free: false,
        }];
        for at in [0., 2.] {
            e.scenes.push(FrameScene {
                at,
                rects: e.rects.clone(),
                framing: None,
                camera_tween: None,
            });
        }
        let first = e.privacy_layout();
        e.scene = 1;
        assert_eq!(e.privacy_layout(), first);
        e.rects.clear();
        let second = e.privacy_layout();
        assert_ne!(first, second);
        e.save_scene();
        e.scene = 0;
        e.rects = e.scenes[0].rects.clone();
        assert_eq!(e.privacy_layout(), second);
    }

    #[test]
    fn synthetic_categories_no_payload_in_project() {
        let mut o = Options::default();
        o.enabled[6] = true;
        o.custom = "секретный маркер;личный код".into();
        for (text, kind) in [
            ("+7 (000) 555-01-23", Kind::Phone),
            ("qa@example.test", Kind::Email),
            ("0000 0000 0000 0000", Kind::Bank),
            ("192.0.2.1:8080", Kind::Ip),
            ("2001:db8::1", Kind::Ip),
            ("Новое сообщение", Kind::Notice),
            ("это СЕКРЕТНЫЙ МАРКЕР", Kind::Phrase),
        ] {
            assert_eq!(classify(text, &o), Some(kind), "{kind:?}");
            let mut found = Vec::new();
            push_detection(
                &mut found,
                kind,
                [0.1, 0.2, 0.4, 0.3],
                1.,
                (0., 2.),
                &o,
                false,
            );
            assert!(!serde_json::to_string(&found).unwrap().contains(text));
        }
        assert_eq!(classify("999.0.3.400", &o), None);
        assert_eq!(classify("Уровень 12 · 04:39", &o), None);
        o.enabled[1] = false;
        assert_eq!(classify("qa@example.test", &o), None);
    }
    #[test]
    fn masks_follow_motion_allow_edits_and_survive_rescans() {
        let mut shield = Shield::default();
        let opts = Options::default();
        for (t, x) in [(0.5, 0.2), (0.75, 0.25), (1.0, 0.30)] {
            push_detection(
                &mut shield.areas,
                Kind::Email,
                [x, 0.2, x + 0.2, 0.26],
                t,
                (0., 2.),
                &opts,
                false,
            );
        }
        assert_eq!(shield.areas.len(), 1);
        assert!((shield.areas[0].active(0.625).unwrap()[0] - 0.225).abs() < 1e-7);
        let other = Area::custom([0.3, 0.2, 0.7, 0.4], 1., 1.9);
        shield.areas.push(other);
        assert!(shield.merge_next(0));
        assert!(shield.areas[0].active(1.).unwrap()[2] >= 0.7);
        shield.replace_range(0., 2., vec![]);
        assert_eq!(shield.areas.len(), 1);
    }
    #[test]
    #[ignore = "requires Windows OCR and synthetic editorQA/ocr-all.gray"]
    fn notification_and_custom_phrase_remain_independent() {
        let root = std::env::var_os("FC_PROFILE_DIR").expect("isolated QA profile");
        let pixels = std::fs::read(std::path::PathBuf::from(root).join("ocr-all.gray")).unwrap();
        assert_eq!(pixels.len(), 1280 * 800);
        let mut opts = Options::default();
        opts.enabled[Kind::Phrase as usize] = true;
        opts.custom = "studio garden".to_owned();
        let engine = Ocr::open().unwrap();
        let hits = engine.read(&pixels, 1280, 800, &opts).unwrap();
        for kind in [
            Kind::Phone,
            Kind::Email,
            Kind::Ip,
            Kind::Bank,
            Kind::Notice,
            Kind::Phrase,
        ] {
            assert!(hits.iter().any(|(k, _)| *k == kind), "{kind:?}");
        }
        opts.enabled[Kind::Bank as usize] = false;
        let without_bank = engine.read(&pixels, 1280, 800, &opts).unwrap();
        assert!(!without_bank.iter().any(|(k, _)| *k == Kind::Bank));
        opts.enabled = [false; 7];
        opts.enabled[Kind::Phrase as usize] = true;
        let filtered = engine.read(&pixels, 1280, 800, &opts).unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].0, Kind::Phrase);
    }

    #[test]
    #[ignore = "requires Windows OCR language pack and synthetic editorQA/ocr.png"]
    fn windows_ocr_reads_synthetic_frame() {
        let path = std::path::PathBuf::from(
            std::env::var_os("FC_PROFILE_DIR").expect("isolated QA profile"),
        )
        .join("ocr.png");
        let gray = image::open(path).unwrap().to_luma8();
        let engine = Ocr::open().unwrap();
        let hits = engine
            .read(
                gray.as_raw(),
                gray.width() as usize,
                gray.height() as usize,
                &Options::default(),
            )
            .unwrap();
        for k in [Kind::Email, Kind::Phone, Kind::Ip, Kind::Bank] {
            assert!(hits.iter().any(|(kind, _)| *kind == k), "{k:?}");
        }
    }
}
