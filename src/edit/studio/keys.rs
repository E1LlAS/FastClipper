//! Animation keys for main video/audio use absolute source time. An
//! overlay's keys are local to its in-point, so a drag carries its curve.
use super::super::{Layer, TextSt};
use super::{Edit, Rect4, Studio, center, fit_rect};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum Target {
    Frame(usize),
    Label(usize),
    Banner(usize),
    Blur(usize),
    Sound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum Param {
    X,
    Y,
    Scale,
    Rotate,
    Opacity,
    Width,
    Height,
    PanX,
    PanY,
    Zoom,
    Strength,
    Volume,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub(crate) enum Curve {
    Linear,
    #[default]
    Smooth,
    EaseIn,
    EaseOut,
    Hold,
}

impl Curve {
    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => crate::t("Линейно"),
            Self::Smooth => crate::t("Плавно"),
            Self::EaseIn => crate::t("Ускорение"),
            Self::EaseOut => crate::t("Замедление"),
            Self::Hold => crate::t("Скачок"),
        }
    }
    fn map(self, x: f64) -> f64 {
        match self {
            Self::Linear => x,
            Self::Smooth => x * x * (3. - 2. * x),
            Self::EaseIn => x * x,
            Self::EaseOut => x * (2. - x),
            Self::Hold => 0.,
        }
    }
    fn expr(self, x: &str) -> String {
        match self {
            Self::Linear => x.into(),
            Self::Smooth => format!("({x}*{x}*(3-2*{x}))"),
            Self::EaseIn => format!("({x}*{x})"),
            Self::EaseOut => format!("({x}*(2-{x}))"),
            Self::Hold => "0".into(),
        }
    }
}
impl Param {
    pub fn info(self) -> (&'static str, f64, f64, f64) {
        match self {
            Self::X => (crate::t("По горизонтали"), -100., 100., 0.),
            Self::Y => (crate::t("По вертикали"), -100., 100., 0.),
            Self::Scale => (crate::t("Масштаб"), 5., 400., 100.),
            Self::Rotate => (crate::t("Поворот"), -360., 360., 0.),
            Self::Opacity => (crate::t("Непрозрачность"), 0., 100., 100.),
            Self::Width => (crate::t("Ширина"), 5., 300., 100.),
            Self::Height => (crate::t("Высота"), 5., 300., 100.),
            Self::PanX => (crate::t("Камера X"), -100., 100., 0.),
            Self::PanY => (crate::t("Камера Y"), -100., 100., 0.),
            Self::Zoom => (crate::t("Приближение"), 25., 500., 100.),
            Self::Strength => (crate::t("Размытие"), 1., 100., 65.),
            Self::Volume => (crate::t("Громкость"), 0., 300., 100.),
        }
    }
    pub fn limit(self, value: f64) -> f64 {
        let (_, lo, hi, rest) = self.info();
        if value.is_finite() {
            value.clamp(lo, hi)
        } else {
            rest
        }
    }
}
impl Target {
    pub fn params(self) -> &'static [Param] {
        use Param::*;
        match self {
            Self::Frame(_) => &[
                X, Y, Scale, Rotate, Opacity, Width, Height, PanX, PanY, Zoom,
            ],
            Self::Label(_) => &[X, Y, Scale, Opacity],
            Self::Banner(_) => &[X, Y],
            Self::Blur(_) => &[Strength],
            Self::Sound => &[Volume],
        }
    }
    pub fn title(self) -> String {
        match self {
            Self::Frame(i) => crate::tf!("Рамка {}", i.saturating_add(1)),
            Self::Label(i) => crate::tf!("Текст {}", i.saturating_add(1)),
            Self::Banner(i) => crate::tf!("Медиа {}", i.saturating_add(1)),
            Self::Blur(i) => crate::tf!("Размытие {}", i.saturating_add(1)),
            Self::Sound => crate::t("Звук").into(),
        }
    }
    pub fn layer(self) -> Option<Layer> {
        match self {
            Self::Label(i) => Some(Layer::Text(i)),
            Self::Banner(i) => Some(Layer::Banner(i)),
            Self::Blur(i) => Some(Layer::Blur(i)),
            _ => None,
        }
    }
    pub fn object_start(self, e: &Edit) -> Option<f64> {
        match self {
            Self::Label(i) => e.texts.get(i).map(|t| t.at),
            Self::Banner(i) => e.banners.get(i).map(|b| b.t),
            Self::Blur(i) => e.blurs.get(i).map(|r| r.at),
            _ => None,
        }
    }
    pub fn local_time(self, e: &Edit, source: f64, output: f64) -> f64 {
        match self {
            Self::Banner(i) if i < e.banners.len() => output - e.cm(e.banners[i].t) - e.shift(i),
            _ => self
                .object_start(e)
                .map_or(source, |t| output - e.mapped_time(t.max(0.)) + (-t).max(0.)),
        }
    }
    pub fn rest(self, e: &Edit, param: Param) -> f64 {
        match self {
            Self::Sound => e.volume as f64 * 100.,
            Self::Blur(i) => e.blurs.get(i).map_or(param.info().3, |r| r.strength),
            _ => param.info().3,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct Key {
    pub at: f64,
    pub value: f64,
    pub curve: Curve,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct Track {
    pub target: Target,
    pub param: Param,
    pub keys: Vec<Key>,
}
pub const SNAP: f64 = 1. / 60.;
impl Track {
    pub fn exact(&self, at: f64) -> Option<usize> {
        let i = self.keys.partition_point(|k| k.at < at - SNAP);
        self.keys
            .get(i)
            .filter(|k| (k.at - at).abs() <= SNAP)
            .map(|_| i)
    }
    pub fn put(&mut self, mut key: Key) {
        if !key.at.is_finite() {
            return;
        }
        key.value = self.param.limit(key.value);
        if let Some(i) = self.exact(key.at) {
            self.keys.remove(i);
        }
        let i = self.keys.partition_point(|k| k.at < key.at);
        self.keys.insert(i, key);
    }
    pub fn value(&self, at: f64) -> Option<f64> {
        let i = self.keys.partition_point(|k| k.at <= at + 1e-8);
        let a = *self.keys.get(i.saturating_sub(1))?;
        let Some(b) = self.keys.get(i) else {
            return Some(self.param.limit(a.value));
        };
        if i == 0 {
            return Some(self.param.limit(a.value));
        }
        let u = ((at - a.at) / (b.at - a.at).max(1e-8)).clamp(0., 1.);
        Some(
            self.param
                .limit(a.value + (b.value - a.value) * a.curve.map(u)),
        )
    }
    /// A balanced expression keeps FFmpeg's expression parser depth bounded
    /// even for an hour-long project. All inputs are typed and numeric.
    pub fn expression(&self, time: &str) -> Option<String> {
        fn subtree(track: &Track, lo: usize, hi: usize, t: &str) -> String {
            let keys = &track.keys;
            if lo == hi {
                let a = keys[lo];
                let v = track.param.limit(a.value);
                let Some(b) = keys.get(lo + 1) else {
                    return format!("({v:.8})");
                };
                let x = format!(
                    "clip((({t})-({:.8}))/{:.8},0,1)",
                    a.at,
                    (b.at - a.at).max(1e-8)
                );
                return format!(
                    "(({v:.8})+({:.8})*{})",
                    track.param.limit(b.value) - v,
                    a.curve.expr(&x)
                );
            }
            let mid = lo + (hi - lo) / 2;
            format!(
                "if(lt(({t}),{:.8}),{},{})",
                keys[mid + 1].at,
                subtree(track, lo, mid, t),
                subtree(track, mid + 1, hi, t)
            )
        }
        let last = self.keys.len().checked_sub(1)?;
        Some(subtree(self, 0, last, time))
    }
}
impl Studio {
    pub fn track(&self, target: Target, param: Param) -> Option<&Track> {
        self.tracks
            .iter()
            .find(|t| t.target == target && t.param == param && !t.keys.is_empty())
    }
    pub fn put_key(&mut self, target: Target, param: Param, key: Key) {
        if let Some(t) = self
            .tracks
            .iter_mut()
            .find(|t| t.target == target && t.param == param)
        {
            t.put(key);
            return;
        }
        let mut track = Track {
            target,
            param,
            keys: vec![],
        };
        track.put(key);
        if !track.keys.is_empty() {
            self.tracks.push(track);
        }
    }
    pub fn value(&self, target: Target, param: Param, time: f64, rest: f64) -> f64 {
        self.track(target, param)
            .and_then(|k| k.value(time))
            .unwrap_or(rest)
    }
    pub fn insert_frame(&mut self, index: usize) {
        for track in &mut self.tracks {
            if let Target::Frame(i) = &mut track.target
                && *i >= index
            {
                *i = i.saturating_add(1);
            }
        }
        for p in &mut self.follows {
            if p.slot >= index {
                p.slot = p.slot.saturating_add(1);
            }
        }
        for p in &mut self.cutouts {
            if p.slot >= index {
                p.slot = p.slot.saturating_add(1);
            }
        }
    }
    /// Analysis replaces automatic masks in bulk. Keep every manual track
    /// attached to the same region even when automatic ones were interleaved.
    pub(crate) fn remap_blurs(&mut self, indices: &[Option<usize>]) {
        self.tracks.retain_mut(|track| {
            let Target::Blur(i) = &mut track.target else {
                return true;
            };
            let Some(Some(next)) = indices.get(*i) else {
                return false;
            };
            *i = *next;
            true
        });
    }
    pub fn remove_object(&mut self, target: Target) {
        use Target::*;
        self.tracks.retain_mut(|t| {
            if t.target == target {
                return false;
            }
            match (&mut t.target, target) {
                (Label(i), Label(j))
                | (Banner(i), Banner(j))
                | (Blur(i), Blur(j))
                | (Frame(i), Frame(j))
                    if *i > j =>
                {
                    *i -= 1
                }
                _ => {}
            }
            true
        });
        if let Frame(i) = target {
            self.follows.retain_mut(|p| {
                if p.slot == i {
                    return false;
                }
                if p.slot > i {
                    p.slot -= 1;
                }
                true
            });
            self.cutouts.retain_mut(|p| {
                if p.slot == i {
                    return false;
                }
                if p.slot > i {
                    p.slot -= 1;
                }
                true
            });
        }
    }
    pub fn label(&self, i: usize, at: f64, mut state: TextSt) -> TextSt {
        use Param::*;
        let f = |param| self.value(Target::Label(i), param, at, param.info().3) as f32 / 100.;
        state.dx += f(X);
        state.dy += f(Y);
        state.alpha *= f(Opacity);
        state.scale *= f(Scale);
        state
    }
    pub fn banner_expr(
        &self,
        i: usize,
        start: f64,
        size: (u32, u32),
        x: String,
        y: String,
        slide: (bool, bool, &str),
    ) -> (String, String) {
        let coord = |p, base: String, dim: u32, animated: bool| {
            let motion = if animated { slide.2 } else { "1" };
            let t = format!("t-{start:.9}");
            self.track(Target::Banner(i), p)
                .and_then(|k| k.expression(&t))
                .map_or_else(
                    || base.clone(),
                    |v| format!("({base})+({v})*{dim}*({motion})/100"),
                )
        };
        (
            coord(Param::X, x, size.0, slide.0),
            coord(Param::Y, y, size.1, slide.1),
        )
    }
    pub fn frame_crop(&self, slot: usize, source: f64, base: Rect4) -> Rect4 {
        use Param::*;
        let crop = self
            .follows
            .iter()
            .rev()
            .filter(|p| p.slot == slot)
            .find_map(|p| p.at(source))
            .unwrap_or(base);
        let f = |param| self.value(Target::Frame(slot), param, source, param.info().3) / 100.;
        let [x, y] = center(crop);
        let zoom = f(Zoom);
        let (w, h) = (crop[2] - crop[0], crop[3] - crop[1]);
        let scale = (1. / zoom).min(1. / w.max(h).max(1e-8));
        fit_rect(
            [x + f(PanX), y + f(PanY)],
            [w * scale, h * scale],
            super::WHOLE,
        )
    }
    pub fn transform(
        &self,
        slot: usize,
        source: f64,
        dst: [f32; 4],
        size: (f32, f32),
    ) -> ([f32; 4], f32, f32) {
        use Param::*;
        let f =
            |param| self.value(Target::Frame(slot), param, source, param.info().3) as f32 / 100.;
        let x = (dst[0] + dst[2]) * 0.5 + size.0 * f(X);
        let y = (dst[1] + dst[3]) * 0.5 + size.1 * f(Y);
        let w = (dst[2] - dst[0]) * 0.5 * f(Scale) * f(Width);
        let h = (dst[3] - dst[1]) * 0.5 * f(Scale) * f(Height);
        (
            [x - w, y - h, x + w, y + h],
            (f(Rotate) * 100.).to_radians(),
            f(Opacity),
        )
    }
}

impl Edit {
    pub(crate) fn studio_preset(&self) -> Studio {
        // Never transfer another clip's voice, private metadata or person
        // tracks. Main tracks are rebased onto the new trim's source clock.
        let mut studio = Studio {
            tracks: self.studio.tracks.clone(),
            ..Studio::default()
        };
        for track in &mut studio.tracks {
            if matches!(track.target, Target::Frame(_) | Target::Sound) {
                for k in &mut track.keys {
                    k.at -= self.a
                }
            }
        }
        studio
    }
    pub(crate) fn load_studio_keys(
        &mut self,
        pr: &super::super::Preset,
        banners: &[Option<usize>],
    ) {
        let scale = if pr.template_duration > 0. {
            (self.span() / pr.template_duration).min(1.).max(0.)
        } else {
            1.
        };
        self.studio.tracks = pr.studio.tracks.clone();
        self.studio.tracks.retain_mut(|t| {
            let main = matches!(t.target, Target::Frame(_) | Target::Sound);
            match t.target {
                Target::Banner(i) => {
                    if let Some(Some(j)) = banners.get(i) {
                        t.target = Target::Banner(*j);
                    } else {
                        return false;
                    }
                }
                Target::Label(i) if i >= self.texts.len() => return false,
                Target::Blur(i) if i >= self.blurs.len() => return false,
                _ => {}
            }
            if main {
                for k in &mut t.keys {
                    k.at = self.a + k.at * scale;
                }
            }
            !t.keys.is_empty()
        });
    }
    pub(crate) fn animated_blur(
        &self,
        i: usize,
        source: f64,
        output: f64,
    ) -> Option<super::super::BlurRegion> {
        let mut b = self.blurs.get(i)?.clone();
        let target = Target::Blur(i);
        if let Some(t) = self.studio.track(target, Param::Strength) {
            let clock = target.local_time(self, source, output);
            b.strength = t.value(clock).unwrap_or(b.strength);
        }
        Some(b)
    }
    pub(crate) fn blur_filter(&self, i: usize, start: f64, end: f64, active: &str) -> String {
        let mut b = self.blurs[i].clone();
        let (w, h) = self.out_size();
        let constant = b.radius(w, h);
        let Some(t) = self.studio.track(Target::Blur(i), Param::Strength) else {
            return format!(
                "boxblur=luma_radius={constant}:luma_power=2:chroma_radius={}:chroma_power=2:enable='{active}'",
                constant / 2
            );
        };
        let mut commands = Vec::new();
        let mut prev = 0;
        for frame in ((start * 30. - 1e-7).ceil() as i64)..((end * 30. - 1e-7).ceil() as i64) {
            let at = frame as f64 / 30.;
            b.strength = t.value(at - start + (-b.at).max(0.)).unwrap_or(b.strength);
            let r = b.radius(w, h);
            if r == prev {
                continue;
            }
            // avgblur accepts runtime size commands; boxblur only accepts
            // an expression evaluated when the stream is initialized.
            commands.push(format!("{:.7} avgblur@ka{i} sizeX {r},avgblur@ka{i} sizeY {r},avgblur@kb{i} sizeX {r},avgblur@kb{i} sizeY {r}",(at-0.00001).max(0.)));
            prev = r;
        }
        let dynamic = if commands.is_empty() {
            String::new()
        } else {
            format!("sendcmd=c='{}',", commands.join(";"))
        };
        format!(
            "{dynamic}avgblur@ka{i}=sizeX={constant}:sizeY={constant}:enable='{active}',avgblur@kb{i}=sizeX={constant}:sizeY={constant}:enable='{active}'"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pair(curve: Curve) -> Track {
        Track {
            target: Target::Frame(0),
            param: Param::Scale,
            keys: vec![
                Key {
                    at: 0.,
                    value: 100.,
                    curve,
                },
                Key {
                    at: 2.,
                    value: 150.,
                    curve,
                },
            ],
        }
    }
    #[test]
    fn easing_hold_clamp_and_replacing_keys() {
        for (curve, value) in [
            (Curve::Linear, 112.5),
            (Curve::Smooth, 107.8125),
            (Curve::EaseIn, 103.125),
            (Curve::EaseOut, 121.875),
            (Curve::Hold, 100.),
        ] {
            let mut k = pair(curve);
            assert_eq!(k.value(-1.), Some(100.));
            assert_eq!(k.value(0.5), Some(value));
            assert_eq!(k.value(2.), Some(150.));
            assert_eq!(k.value(9.), Some(150.));
            k.put(Key {
                at: 2.001,
                value: 2000.,
                curve,
            });
            assert_eq!(k.keys.len(), 2);
            assert_eq!(k.value(9.), Some(400.));
        }
    }
    #[test]
    fn auto_rescan_keeps_keys_with_manual_regions() {
        let mut studio = Studio::default();
        for target in [
            Target::Blur(0),
            Target::Blur(1),
            Target::Blur(3),
            Target::Label(0),
            Target::Blur(9),
        ] {
            studio.tracks.push(Track {
                target,
                ..pair(Curve::Linear)
            });
        }
        studio.remap_blurs(&[None, Some(0), None, Some(1)]);
        assert_eq!(
            studio.tracks.iter().map(|t| t.target).collect::<Vec<_>>(),
            [Target::Blur(0), Target::Blur(1), Target::Label(0)]
        );
    }

    #[test]
    fn keyframes_round_trip_rebase_and_stay_with_layer() {
        let mut e = Edit::default();
        e.b = 4.;
        e.dur = 4.;
        e.studio.tracks.push(pair(Curve::Smooth));
        e.studio.tracks.push(Track {
            target: Target::Label(1),
            ..pair(Curve::Linear)
        });
        e.studio.remove_object(Target::Label(0));
        assert_eq!(e.studio.tracks[1].target, Target::Label(0));
        let saved = serde_json::to_string(&e).unwrap();
        let mut copy: Edit = serde_json::from_str(&saved).unwrap();
        assert_eq!(e.studio.tracks, copy.studio.tracks);
        let preset = e.to_preset("test");
        copy.a = 10.;
        copy.b = 12.;
        copy.load_studio_keys(&preset, &[]);
        assert_eq!(copy.studio.tracks[0].value(10.5), Some(125.));
        let old: Edit = serde_json::from_str("{}").unwrap();
        assert!(old.studio_can_split());
    }
}
