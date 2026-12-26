//! Geometry of visible scene items in the OBS base canvas.
use serde_json::Value;

pub(super) fn finite(v: &Value, k: &str) -> Option<f64> {
    v[k].as_f64().filter(|n| n.is_finite())
}
type Point = [f64; 2];
type Rect = [f64; 4];

// Keep the polygon until the last parent has been applied. Clipping a rotated
// item's axis-aligned box would report pixels that are not on the canvas.
fn clip(mut polygon: Vec<Point>, bounds: Rect) -> Vec<Point> {
    for (edge, &v) in bounds.iter().enumerate() {
        let axis = edge % 2;
        let inside = |p: Point| if edge < 2 { p[axis] >= v } else { p[axis] <= v };
        let Some(mut a) = polygon.last().copied() else {
            break;
        };
        let mut result = Vec::with_capacity(polygon.len() + 2);
        for b in polygon {
            if inside(a) != inside(b) {
                let fraction = (v - a[axis]) / (b[axis] - a[axis]);
                let mut p = [v, v];
                p[1 - axis] = a[1 - axis] + fraction * (b[1 - axis] - a[1 - axis]);
                result.push(p);
            }
            if inside(b) {
                result.push(b)
            }
            a = b;
        }
        polygon = result;
    }
    polygon
}

// libobs aligns using *signed* integer pixel dimensions, including when a
// source is flipped without bounds. Centred odd dimensions truncate at zero.
fn offset(length: f64, flags: u64) -> f64 {
    if flags & 2 != 0 {
        length.trunc()
    } else if flags & 1 != 0 {
        0.
    } else {
        (length * 0.5).trunc()
    }
}
#[derive(Clone, Debug)]
pub(super) struct Frame {
    visible: Rect,
    scale: Point,
    inside: Point,
    pivot: Point,
    position: Point,
    rotation: (f64, f64),
    clip_box: Option<Rect>,
}
impl Frame {
    pub(super) fn read(t: &Value) -> Option<Self> {
        let axis = |size: &str, source: &str, factor: &str, before: &str, after: &str| {
            let scale = finite(t, factor).unwrap_or(1.);
            if scale == 0. {
                return None;
            }
            let src = finite(t, source).or_else(|| Some(finite(t, size)?.abs() / scale.abs()))?;
            let from = finite(t, before).unwrap_or(0.);
            let to = src - finite(t, after).unwrap_or(0.);
            (from >= 0. && to > from && to <= src && src.is_finite()).then_some((from, to, scale))
        };
        let (l, r, sx) = axis("width", "sourceWidth", "scaleX", "cropLeft", "cropRight")?;
        let (u, b, sy) = axis("height", "sourceHeight", "scaleY", "cropTop", "cropBottom")?;
        let mut scale = [sx, sy];
        let mut size = [(r - l) * sx, (b - u) * sy];
        let mut inside = [0., 0.];
        let mut clip_box = None;
        let mode = t["boundsType"].as_str().unwrap_or("OBS_BOUNDS_NONE");
        if mode != "OBS_BOUNDS_NONE" {
            let width = finite(t, "boundsWidth")?;
            let height = finite(t, "boundsHeight")?;
            if width <= 0. || height <= 0. {
                return None;
            }
            let x = width / size[0].abs();
            let y = height / size[1].abs();
            let f = match mode {
                "OBS_BOUNDS_STRETCH" => [x, y],
                "OBS_BOUNDS_SCALE_INNER" => [x.min(y); 2],
                "OBS_BOUNDS_SCALE_OUTER" => [x.max(y); 2],
                "OBS_BOUNDS_SCALE_TO_WIDTH" => [x; 2],
                "OBS_BOUNDS_SCALE_TO_HEIGHT" => [y; 2],
                "OBS_BOUNDS_MAX_ONLY" => [x.min(y).min(1.); 2],
                _ => return None,
            };
            let align = t["boundsAlignment"].as_u64().unwrap_or(0);
            for i in 0..2 {
                scale[i] *= f[i];
                let draw = size[i] * f[i];
                size[i] = [width, height][i];
                inside[i] = offset(size[i] - draw.abs(), align >> (i * 2)) - draw.min(0.);
            }
            if t["cropToBounds"] == true {
                clip_box = Some([0., 0., width, height]);
            }
        }
        if !scale
            .into_iter()
            .chain(size)
            .chain(inside)
            .all(f64::is_finite)
        {
            return None;
        }
        let align = t["alignment"].as_u64().unwrap_or(5);
        Some(Self {
            visible: [l, u, r, b],
            scale,
            inside,
            pivot: [offset(size[0], align), offset(size[1], align >> 2)],
            position: [finite(t, "positionX")?, finite(t, "positionY")?],
            rotation: finite(t, "rotation").unwrap_or(0.).to_radians().sin_cos(),
            clip_box,
        })
    }
    fn place(&self, mut polygon: Vec<Point>) -> Vec<Point> {
        for p in &mut polygon {
            for (i, v) in p.iter_mut().enumerate() {
                *v = (*v - self.visible[i]) * self.scale[i] + self.inside[i];
            }
        }
        if let Some(bounds) = self.clip_box {
            polygon = clip(polygon, bounds)
        }
        let (s, c) = self.rotation;
        for p in &mut polygon {
            let x = p[0] - self.pivot[0];
            let y = p[1] - self.pivot[1];
            *p = [
                self.position[0] + x * c - y * s,
                self.position[1] + x * s + y * c,
            ];
        }
        polygon
    }
    /// Parents are ordered from the program scene down to the item's group.
    pub(super) fn rect(&self, width: f64, height: f64, parents: &[&Frame]) -> Option<Rect> {
        if !width.is_finite() || !height.is_finite() || width < 1. || height < 1. {
            return None;
        }
        let [l, t, r, b] = self.visible;
        let mut corners = self.place(vec![[l, t], [l, b], [r, b], [r, t]]);
        for parent in parents.iter().rev() {
            corners = parent.place(clip(corners, parent.visible));
        }
        let mut result = [1.0f64, 1., 0., 0.];
        for [x, y] in clip(corners, [0., 0., width, height]) {
            if !x.is_finite() || !y.is_finite() {
                return None;
            }
            let (x, y) = (x / width, y / height);
            result = [
                result[0].min(x),
                result[1].min(y),
                result[2].max(x),
                result[3].max(y),
            ];
        }
        (result[2] > result[0] && result[3] > result[1]).then_some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn rect(value: Value) -> Option<Rect> {
        Frame::read(&value)?.rect(1000., 500., &[])
    }
    #[test]
    fn mirror_crop_and_alignment() {
        assert_eq!(
            rect(
                json!({"sourceWidth":500,"sourceHeight":300,"scaleX":-0.5,"scaleY":0.5,
            "cropLeft":40,"cropRight":60,"cropTop":100,"positionX":1000,"positionY":400,"alignment":5})
            ),
            Some([0.8, 0.8, 1., 1.])
        );
        assert_eq!(
            rect(json!({"width":201,"height":101,"positionX":100,"positionY":50,"alignment":0})),
            Some([0., 0., 0.201, 0.202])
        );
        assert_eq!(
            rect(
                json!({"sourceWidth":100,"sourceHeight":100,"cropLeft":100,"scaleX":1,"positionX":100,"positionY":100})
            ),
            None
        );
    }
    #[test]
    fn fitted_and_overflowing_bounds() {
        let mut obj = json!({"width":400,"height":100,"boundsWidth":200,"boundsHeight":200,"boundsType":"OBS_BOUNDS_SCALE_INNER",
            "positionX":500,"positionY":250,"alignment":0,"boundsAlignment":0});
        assert_eq!(rect(obj.clone()), Some([0.4, 0.45, 0.6, 0.55]));
        obj["boundsType"] = "OBS_BOUNDS_SCALE_OUTER".into();
        assert_eq!(rect(obj.clone()), Some([0.1, 0.3, 0.9, 0.7]));
        obj["cropToBounds"] = true.into();
        assert_eq!(rect(obj.clone()), Some([0.4, 0.3, 0.6, 0.7]));
        obj["boundsType"] = "OBS_BOUNDS_STRETCH".into();
        assert_eq!(rect(obj), Some([0.4, 0.3, 0.6, 0.7]));
    }
    #[test]
    fn rotated_item_misses_corner_of_canvas() {
        let obj = json!({"width":100,"height":100,"positionX":-49,"positionY":-49,"alignment":0,"rotation":45});
        assert_eq!(rect(obj), None);
    }
    #[test]
    fn parent_item_crop_and_scale_are_in_source_space() {
        let outer=Frame::read(&json!({"width":400,"sourceWidth":800,"sourceHeight":400,"scaleX":0.5,"scaleY":0.5,"cropLeft":100,"positionX":400,"positionY":250})).unwrap();
        let child =
            Frame::read(&json!({"width":200,"height":100,"positionX":0,"positionY":0})).unwrap();
        assert_eq!(
            child.rect(1000., 500., &[&outer]),
            Some([0.4, 0.5, 0.45, 0.6])
        );
    }
}
