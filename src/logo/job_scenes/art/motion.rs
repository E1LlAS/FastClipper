use super::*;

const INK: Color32 = Color32::from_rgb(35, 32, 49);
const WIND: Color32 = Color32::from_rgb(166, 230, 249);

fn shape_contains(body: Silhouette, point: Pos2) -> bool {
    if !body.0.contains(point) {
        return false;
    }
    let (left, right) = rounded_span(body, point.y);
    (left..=right).contains(&point.x)
}

fn row_outside(palm: Silhouette, body: Option<Silhouette>, y: f32) -> [(f32, f32); 2] {
    let (l, r) = rounded_span(palm, y);
    let Some(body) = body else { return [(l, r), (r, r)] };
    let (a, b) = rounded_span(body, y);
    [(l, a.clamp(l, r)), (b.clamp(l, r), r)]
}

fn palm_contour(body: Color32, preferred: Color32) -> Color32 {
    let luma = |c: Color32| {
        let c = egui::Rgba::from(c);
        0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
    };
    let (a, b) = (luma(body), luma(preferred));
    if (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 3. {
        preferred
    } else if a > 0.179 {
        INK
    } else {
        Color32::WHITE
    }
}

/// Joint scene kept unchanged. Working poses use the small gripping palm below.
pub(super) fn palm(painter: &Painter, body: Silhouette, p: &Pal, c: Pos2, size: f32) {
    palm_shape(painter,body,p,c,Vec2::splat(size),(size * 0.28).round().max(1.) as u8);
}

fn phone_palm(painter: &Painter, body: Silhouette, p: &Pal, c: Pos2, size: f32, visibility: f32) {
    let dim = vec2(0.145, 0.177) * size * visibility;
    let radius = (size * visibility * 0.051).round().max(1.) as u8;
    palm_shape(painter,body,p,c,dim,radius);
}

/// The detached phone-scene block, cut out wherever its fill would obscure
/// the real rounded body. Only the overlapping perimeter gets an outline.
fn palm_shape(painter: &Painter, body: Silhouette, p: &Pal, c: Pos2, dim: Vec2, radius: u8) {
    if dim.x < 1. { return; }
    let size = dim.x;
    let fill = mix(p.logo, Color32::WHITE, 0.18);
    let rect = Rect::from_center_size(c, dim);
    let palm = (rect, radius);
    if hand_overlap(palm, body, 0.).is_empty() {
        painter.rect_filled(rect, radius, fill);
        return;
    }

    let mut mesh = egui::epaint::Mesh::default();
    let ranges = [rect.top(), body.0.top().clamp(rect.top(), rect.bottom()),
        body.0.bottom().clamp(rect.top(), rect.bottom()), rect.bottom()];
    for ys in ranges.windows(2).filter(|ys| ys[1] > ys[0]) {
        let over = body.0.y_range().contains((ys[0] + ys[1]) * 0.5).then_some(body);
        let steps = ((ys[1] - ys[0]) * 1.6).ceil().clamp(2., 32.) as usize;
        let mut y0 = ys[0];
        let mut rows0 = row_outside(palm, over, y0);
        for i in 1..=steps {
            let y1 = lerp(ys[0], ys[1], i as f32 / steps as f32);
            let rows1 = row_outside(palm, over, y1);
            for ((l0, r0), (l1, r1)) in rows0.into_iter().zip(rows1) {
                if r0 <= l0 && r1 <= l1 {
                    continue;
                }
                let index = mesh.vertices.len() as u32;
                for at in [pos2(l0, y0), pos2(r0, y0), pos2(l1, y1), pos2(r1, y1)] {
                    mesh.colored_vertex(at, fill);
                }
                mesh.add_triangle(index, index + 1, index + 2);
                mesh.add_triangle(index + 1, index + 3, index + 2);
            }
            y0 = y1;
            rows0 = rows1;
        }
    }
    if !mesh.is_empty() {
        painter.add(Shape::mesh(mesh));
    }

    // Only the part of the palm perimeter on the body becomes a visible
    // outline. An outside-only palm has no dark cuff, arm or extra geometry.
    let rr = (radius as f32).min(rect.width().min(rect.height()) * 0.5);
    let mut path = Vec::with_capacity(25);
    for (q, (x, y)) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)].into_iter().enumerate() {
        let origin = c + vec2(x * (rect.width() * 0.5 - rr), y * (rect.height() * 0.5 - rr));
        for n in 0..=5 {
            let angle = std::f32::consts::PI + (q as f32 + n as f32 / 5.) * std::f32::consts::FRAC_PI_2;
            path.push(origin + vec2(angle.cos(), angle.sin()) * rr);
        }
    }
    path.push(path[0]);
    let stroke = Stroke::new((size * 0.13).clamp(0.9, 2.), palm_contour(p.logo, p.logo_eyes));
    let mut run = Vec::new();
    for segment in path.windows(2) {
        let [a, b] = [segment[0], segment[1]];
        let pieces = (a.distance(b) * 2.).ceil().max(1.) as usize;
        for i in 0..pieces {
            let from = a.lerp(b, i as f32 / pieces as f32);
            let to = a.lerp(b, (i + 1) as f32 / pieces as f32);
            if shape_contains(body, from.lerp(to, 0.5)) {
                if run.is_empty() { run.push(from); }
                run.push(to);
            } else if !run.is_empty() {
                painter.add(Shape::line(std::mem::take(&mut run), stroke));
            }
        }
    }
    if !run.is_empty() {
        painter.add(Shape::line(run, stroke));
    }
}

fn ramp(t: f32, start: f32, end: f32) -> f32 { smooth((t - start) / (end - start)) }
fn pulse(t: f32, start: f32, crest: f32, end: f32) -> f32 {
    ramp(t,start,crest) * (1. - ramp(t,crest,end))
}

// Use the original click/phone/ball spring after each authored impact;
// the anticipation and direction are different for every cause.
fn react_spring(t: f32, event: f32) -> f32 {
    let dt = (t-event).max(0.);
    rebound(dt)*(1. - ramp(dt,0.36,0.62))
}
fn on_body(body: Rect, p: Vec2) -> Pos2 {
    body.center() + vec2(p.x*body.width(),p.y*body.height())
}
struct Listen {
    raise: f32,
    center: f32,
    seat: f32,
    lead: f32,
    follow: f32,
    drop: f32,
    pose: Acting,
}

fn listen(t: f32) -> Listen {
    let glance = ramp(t,0.00,0.23);
    let lead = ramp(t,0.15,0.42);
    let follow = ramp(t,0.26,0.53);
    let raise = ramp(t,0.54,0.96);
    let center = ramp(t,0.96,1.22);
    let seat = ramp(t,1.23,1.56);
    let drop = ramp(t,1.58,2.03);
    let fitting = pulse(t,1.30,1.49,1.72);
    let settled = ramp(t,1.72,2.17);
    let nod = pulse(t,2.30,2.61,2.94);
    let lift_body = pulse(t,0.48,0.94,1.23);
    let seat_spring = react_spring(t,1.50);
    Listen {
        raise,center,seat,lead,follow,drop,
        pose: Acting {
            gaze: vec2(0.91*glance*(1.-center), 0.77*glance*(1.-raise) - 0.84*raise*(1.-seat)),
            shut: (0.87*fitting + 0.27*settled + 0.21*nod).min(1.),
            squint: 0.12*settled,
            smile: 0.46*settled,
            squash: -0.84*lift_body + 1.37*fitting - 0.75*seat_spring + 0.43*nod,
            lean: vec2(0.039*glance*(1.-center),-0.058*lift_body + 0.041*fitting
                - 0.041*seat_spring + 0.027*nod),
            ..Default::default()
        }
    }
}

struct Headset {
    center: Pos2,
    half_width: f32,
    rise: f32,
}

fn headset_at(r: Rect, body: Rect, a: &Listen) -> Headset {
    let s=r.width();
    // Fixed hardware: it translates as one rigid piece; head motion provides
    // the weight change, not a rescaling of the band or one drifting earcup.
    let side=r.center()+vec2(0.39,0.48 - 0.62*a.raise)*s;
    let held=pos2(body.center().x,body.center().y+(0.055-0.31*(1.-a.seat))*s);
    Headset {center:side.lerp(held,a.center),half_width:0.575*s,rise:0.625*s}
}

pub(super) fn headphones(painter: &Painter, r: Rect, body: Silhouette, p: &Pal, elapsed: f32) {
    let s = r.width();
    let a = listen(elapsed);
    let b = body.0;
    let mut h = headset_at(r,b,&a);
    let tone = if p.dark { Color32::from_rgb(218,229,248) } else { Color32::from_rgb(191,211,235) };
    let padding = Color32::from_rgb(76,85,113);
    let glint = Color32::from_rgb(244,249,255);
    let rail = (s * 0.104).max(2.9);
    // A real header can sit just 11 pt from the top of the window. Limit
    // travel at that edge, never crop or squash an earcup or its arch.
    let top_in_frame=painter.clip_rect().top()+h.rise+(rail+1.6)*0.5+0.6;
    h.center.y=h.center.y.max(top_in_frame);
    // Outer top arch and softer inner canopy: padding is wide at the crown,
    // tapering into short metal yokes above the large oval cushions.
    let curve = |x: f32, y: f32, span: std::ops::RangeInclusive<usize>| -> Vec<Pos2> {
        span.map(|i| {
            let a = std::f32::consts::PI * i as f32 / 26.;
            h.center + vec2(h.half_width*x*a.cos(), -h.rise*y*a.sin())
        }).collect()
    };
    painter.add(Shape::line(curve(1.,1.,0..=26),Stroke::new(rail+1.6,INK)));
    painter.add(Shape::line(curve(1.,1.,0..=26),Stroke::new(rail*0.82,tone)));
    painter.add(Shape::line(curve(0.96,0.911,4..=22),Stroke::new(rail*0.88,padding)));
    painter.add(Shape::line(curve(0.982,0.997,6..=19),Stroke::new((rail*0.19).max(0.9),glint)));

    for side in [-1.,1.] {
        let cup = h.center + vec2(side*h.half_width,0.055*s);
        let start = on_body(b,vec2(0.08+side*0.40,0.27));
        let lower = on_body(b,vec2(side*0.43,0.36));
        let grip = start.lerp(cup+vec2(side*0.075,0.117)*s,
            if side > 0. {a.lead} else {a.follow}).lerp(lower,a.drop);
        let delay = if side < 0. {0.10} else {0.};
        let visible = ramp(elapsed,0.11+delay,0.40+delay) * (1. - a.drop);
        phone_palm(painter,body,p,grip,s,visible);
        let radii = vec2(0.132,0.227)*s;
        let shell=Rect::from_center_size(cup,radii*2.);
        painter.rect_filled(shell,(s*0.082).ceil() as u8,INK);
        painter.rect_filled(shell.shrink(1.2),(s*0.068).ceil() as u8,tone);
        painter.add(Shape::ellipse_filled(cup+vec2(side*0.041,0.017)*s,radii*0.57,
            Color32::from_rgb(165,184,215)));
        painter.add(Shape::line_segment([
            cup + vec2(side*0.039,-0.119)*s,
            cup + vec2(side*0.072,-0.084)*s],Stroke::new((s*0.020).max(0.8),glint)));
    }
}

struct Cool {
    reach: f32,
    visibility: f32,
    gust: f32,
    pose: Acting,
}

fn cooling(t: f32) -> Cool {
    let intake=pulse(t,0.26,0.56,0.87);
    let impact=pulse(t,0.85,1.10,1.52);
    let relief=pulse(t,1.29,1.64,2.38);
    let recovery=react_spring(t,1.10);
    Cool {
        reach:ramp(t,0.19,0.59)*(1.-ramp(t,1.39,1.84)),
        visibility:ramp(t,0.,0.22)*(1.-ramp(t,1.92,2.40)),
        gust:ramp(t,0.71,0.88)*(1.-ramp(t,1.23,1.59)),
        pose:Acting {
            gaze:vec2(0.88*intake+0.26*relief,0.30*intake),
            shut:0.94*impact,
            squint:0.59*impact,
            smile:0.44*relief,
            squash:-0.28*intake+1.12*impact-0.36*recovery,
            lean:vec2(0.071*intake-0.135*impact+0.044*recovery, 0.035*impact),
            ..Default::default()
        },
    }
}

fn airflow(neck: Pos2, cheek: Pos2, s: f32, lane: f32) -> [Pos2;3] {
    [neck+vec2(0.,lane)*s,
     neck.lerp(cheek,0.54)+vec2(0.,lane*0.67-0.026)*s,
     cheek+vec2(0.,lane*0.59)*s]
}

pub(super) fn fan(painter:&Painter, r:Rect, body:Silhouette, p:&Pal, elapsed:f32) {
    let s=r.width();
    let a=cooling(elapsed);
    if a.visibility<0.01 {return;}
    let c=r.center()+vec2(0.79,0.13)*s;
    let shell=vec2(0.144,0.205)*s;
    let button=c+vec2(0.05,0.242)*s;
    let foot=c+vec2(0.045,0.353)*s;
    let frame=Color32::from_rgb(204,214,245).gamma_multiply(a.visibility);
    let turbine=Color32::from_rgb(126,182,214).gamma_multiply(a.visibility);
    let ink=INK.gamma_multiply(a.visibility);
    let outlet=c-vec2(0.108,0.)*s;
    let cheek=pos2(body.0.right()-0.05*s,body.0.center().y+0.073*s).min(outlet-vec2(0.12*s,-s));
    // Both visible streams start right on the fan grille and cross only the
    // space toward the face. The scene ends rather than looping the gust.
    if a.gust>0.01 {
        for lane in [-0.073,0.066] {
            let path=airflow(outlet,cheek,s,lane);
            painter.add(Shape::line(path.to_vec(),Stroke::new((s*0.049).max(1.5),ink.gamma_multiply(a.gust))));
            painter.add(Shape::line(path.to_vec(),Stroke::new((s*0.026).max(1.0),WIND.gamma_multiply(a.gust))));
        }
    }
    painter.line_segment([c,foot],Stroke::new((s*0.071).max(2.),ink));
    painter.line_segment([foot-vec2(0.109,0.)*s,foot+vec2(0.094,0.)*s],Stroke::new((s*0.065).max(2.),frame));
    phone_palm(painter,body,p,on_body(body.0,vec2(0.405,0.35)).lerp(button,a.reach),s,a.reach*a.visibility);
    painter.add(Shape::ellipse_filled(c+vec2(0.036,0.004)*s,shell,frame));
    painter.add(Shape::ellipse_filled(c,shell,ink));
    let phi=(elapsed-0.67).clamp(0.,0.88)*4.9;
    for n in 0..3 {
        let angle=phi+n as f32*std::f32::consts::TAU/3.;
        let dir=vec2(angle.cos()*0.70,angle.sin());
        painter.line_segment([c,c+dir*(s*0.144)],Stroke::new((s*0.052).max(1.4),turbine));
    }
    painter.add(Shape::ellipse_stroke(c,shell,Stroke::new((s*0.037).max(1.1),frame)));
    painter.circle_filled(c,(s*0.033).max(1.),frame);
    painter.circle_filled(button,(s*0.029).max(0.9),turbine);
}

pub(super) fn acting(scene:Scene, t:f32) -> Option<Acting> {
    match scene {
        Scene::Headphones => Some(listen(t).pose),
        Scene::Fan => Some(cooling(t).pose),
        Scene::Shield | Scene::Screening => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_profile_is_rounded_rectangle_and_body_removes_only_overlapping_fill() {
        let palm=(Rect::from_min_max(pos2(0.,0.),pos2(10.,10.)),2);
        let body=(Rect::from_min_max(pos2(-8.,-2.),pos2(6.,12.)),3);
        assert!(shape_contains(body,pos2(2.,5.)));
        assert!(!shape_contains(body,pos2(8.,5.)));
        assert_eq!(row_outside(palm,Some(body),5.),[(0.,0.),(6.,10.)]);
        assert_eq!(row_outside(palm,Some(body),10.)[1].0,6.-(3.-8_f32.sqrt()));
        assert_eq!(row_outside(palm,None,5.),[(0.,10.),(10.,10.)]);
        assert_eq!(palm_contour(Color32::from_rgb(240,241,245),Color32::WHITE),INK);
    }

    #[test]
    fn fitted_headphones_surround_both_edges_of_a_squashed_body_not_the_eyes() {
        for size in [32.,40.,88.] {
            let r=Rect::from_center_size(pos2(80.,120.),Vec2::splat(size));
            let b=Rect::from_center_size(r.center()+vec2(-2.2,0.4),vec2(size*1.07,size*0.91));
            let a0=listen(0.);
            let extent0=headset_at(r,b,&a0);
            let held=headset_at(r,b,&listen(1.24));
            let worn=headset_at(r,b,&listen(3.4));
            assert!(extent0.center.x > worn.center.x + size*0.35);
            assert_eq!(extent0.half_width,worn.half_width);
            assert_eq!(extent0.rise,worn.rise);
            assert!(held.center.y < worn.center.y);
            assert!(worn.center.y - worn.rise < b.top());
            assert!(worn.center.x - worn.half_width < b.left());
            assert!(worn.center.x + worn.half_width > b.right());
            assert!(worn.half_width - 0.17*size > 0.29*size);
        }
        assert!(listen(1.47).pose.shut > 0.7);
        assert!(listen(2.40).pose.smile > 0.25);
        assert_eq!(listen(20.).drop,1.);
    }

    #[test]
    fn cool_air_moves_left_then_fastik_relaxes_without_repeated_squash() {
        let ready=cooling(0.56);
        let hit=cooling(1.10);
        let rest=cooling(2.40);
        assert_eq!(ready.gust,0.);
        assert!(ready.reach > 0.8 && ready.pose.gaze.x > 0.8);
        assert!(hit.gust > 0.9 && hit.pose.shut > 0.85);
        assert!(hit.pose.lean.x < -0.10 && 0.092*hit.pose.squash*32. > 2.6);
        assert_eq!(rest.visibility,0.);
        assert_eq!(cooling(20.).gust,0.);
        let grille=pos2(40.,22.);
        let face=pos2(27.,24.);
        let flow=airflow(grille,face,32.,-0.075);
        assert_eq!(flow[0].x,grille.x);
        assert_eq!(flow[2].x,face.x);
        assert!(flow.windows(2).all(|p|p[0].x>p[1].x));
        assert!(acting(Scene::Shield,1.).is_none() && acting(Scene::Screening,1.).is_none());
    }
}
