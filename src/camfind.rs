//! Где на стриме вебка. Вебка – прямоугольник, края которого стоят на месте весь клип (внутри и снаружи
//! всё меняется), и внутри которого есть лицо. Лицо ищет SeetaFace (rustface, модель BSD, лежит в программе).
//! Крупное лицо без такой рамки – вебка на весь экран.
use crate::edit::Rect4;
mod scan;
#[cfg(windows)]
mod gpu;

static GPU_FALLBACK: std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);
pub(crate) fn gpu_fallback()->bool { GPU_FALLBACK.load(std::sync::atomic::Ordering::Relaxed) }
struct Finder {
    #[cfg(windows)]
    gpu: Option<gpu::Engine>,
    cpu: Option<Box<dyn rustface::Detector>>,
}
impl Finder {
    fn new()->Self {
        Self {
            #[cfg(windows)]
            gpu:{
                let engine=gpu::Engine::open();
                GPU_FALLBACK.store(engine.is_none() && crate::store::neural_gpu(),std::sync::atomic::Ordering::Relaxed);
                engine
            },
            cpu:None,
        }
    }
    fn find(&mut self, gray:&[u8],w:usize,h:usize,current:&dyn Fn()->bool)->Vec<Face>{
        if !current() || !crate::store::neural(){return vec![];}
        #[cfg(windows)]
        if let Some(engine)=&mut self.gpu {
            match engine.faces(gray,w,h,current) {
                Ok(faces)=>{
                    if engine.device()=="CPU" {GPU_FALLBACK.store(true,std::sync::atomic::Ordering::Relaxed);}
                    return faces;
                }
                Err(_) if !current() || !crate::store::neural()=>return vec![],
                Err(_)=>{
                    self.gpu=None;
                    GPU_FALLBACK.store(true,std::sync::atomic::Ordering::Relaxed);
                    crate::diagnostics::record(format_args!("Вебка | UltraFace недоступен, подключаю SeetaFace на CPU"));
                }
            }
        }
        if self.cpu.is_none(){self.cpu=detector();}
        let Some(cpu)=self.cpu.as_mut() else {return Vec::new()};
        cpu.detect(&rustface::ImageData::new(gray,w as u32,h as u32)).iter().map(|f|{
            let b=f.bbox();
            let sx=W as f32/w as f32;
            let sy=H as f32/h as f32;
            Face{frame:0,x:b.x() as f32*sx,y:b.y() as f32*sy,w:b.width() as f32*sx,h:b.height() as f32*sy}
        }).collect()
    }
}

pub(crate) use scan::scan_frames;

/// Reuse the installed UltraFace/Seeta detector on already decoded frames.
/// Report normalized coordinates in the supplied crop, without mutations
/// to the pre-existing webcam layout analysis.
pub(crate) struct FaceFinder(Finder);
impl FaceFinder {
    pub(crate) fn new()->Self{Self(Finder::new())}
    pub(crate) fn device(&self)->&'static str{
        #[cfg(windows)]
        if let Some(ref engine)=self.0.gpu{return engine.device();}
        "CPU"
    }
    pub(crate) fn boxes(&mut self,gray:&[u8],w:usize,h:usize,stop:&std::sync::atomic::AtomicBool)->Vec<Rect4>{
        if w<20 || h<20 || w.checked_mul(h)!=Some(gray.len()){return vec![]}
        self.0.find(gray,w,h,&||!stop.load(std::sync::atomic::Ordering::Relaxed)).into_iter().map(|b|b.rect().map(|v|v.clamp(0.,1.))).collect()
    }
}

/// Выбираем самое большое окно нужной пропорции без пересечения с
/// исходной вебкой. Даже если для вывода вебку подрезали, в исходнике
/// она по-прежнему занимает всю область, включая срезанные края.
pub fn game_region(cam: Rect4, width_per_height: f64, size: (u32,u32)) -> Rect4 {
    let (mx,my) = (2. / size.0.max(1) as f64, 2. / size.1.max(1) as f64);
    let zones = [
        [0.,0.,cam[0]-mx,1.],
        [cam[2]+mx,0.,1.,1.],
        [0.,0.,1.,cam[1]-my],
        [0.,cam[3]+my,1.,1.],
    ];
    let mut best = [0.,0.,1.,1.];
    let mut best_size = 0.;
    let mut best_offset = f64::MAX;
    for [l,t,r,b] in zones {
        if r <= l || b <= t {continue;}
        let w = (r - l).min((b - t)*width_per_height);
        let h = w/width_per_height;
        let x = (0.5 - w*0.5).clamp(l, (r-w).max(l));
        let y = (0.5 - h*0.5).clamp(t, (b-h).max(t));
        let offset = (x + w*0.5 - 0.5).abs() + (y + h*0.5 - 0.5).abs();
        if w > best_size + 1e-8 || ((w-best_size).abs() <= 1e-8 && offset < best_offset) {
            best_size = w;
            best_offset = offset;
            best = [x,y,(x+w).min(1.),(y+h).min(1.)];
        }
    }
    best
}

const W: usize = 640;
const H: usize = 360;
/// кадры для лиц крупнее: у маленьких вебок лицо иначе меньше 20 точек
const FW: usize = 1280;
const FH: usize = 720;
const N: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub enum Layout {
    /// вебка поверх игры или рядом с экраном: доли кадра
    Split { cam: Rect4, face: Rect4, player: Option<Rect4> },
    /// вебка на весь кадр
    Full,
    /// лиц нет вовсе: игра или экран на весь кадр без вебки
    NoCam,
    /// не нашли: остаётся раскладка по умолчанию
    Unknown,
}

#[derive(Clone, Copy, Debug)]
struct Face {
    frame: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Face {
    fn center(&self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    fn rect(self) -> Rect4 {
        [self.x as f64 / W as f64, self.y as f64 / H as f64,
         (self.x+self.w) as f64 / W as f64, (self.y+self.h) as f64 / H as f64]
    }
}

/// Одно место, где лицо появлялось на разных кадрах. Лица зрителей из
/// меняющегося ролика не должны складываться в один голос за камеру.
#[derive(Clone, Copy)]
struct Track {
    face: Face,
    count: usize,
    movement: f32,
}

fn tracks(faces: &[Face], need: usize) -> Vec<Track> {
    let mut tracks: Vec<Track> = vec![];
    let near = |a: Face, b: Face| {
        let (ax,ay) = a.center();
        let (bx,by) = b.center();
        let ratio = a.h / b.h;
        (0.54..=1.85).contains(&ratio) && (ax-bx).hypot(ay-by) < (a.h+b.h)*0.46
    };
    for &seed in faces {
        let mut matched: [Option<Face>; N] = [None; N];
        for &f in faces {
            if near(seed, f) {
                let slot = &mut matched[f.frame];
                if slot.is_none_or(|old| (old.h-seed.h).abs() > (f.h-seed.h).abs()) { *slot = Some(f); }
            }
        }
        let mut group: Vec<_> = matched.into_iter().flatten().collect();
        if group.len() < need { continue; }
        let count = group.len();
        let mut middle = |value: fn(&Face)->f32| {
            group.sort_by(|a,b| value(a).total_cmp(&value(b)));
            value(&group[count/2])
        };
        let x = middle(|f| f.center().0);
        let y = middle(|f| f.center().1);
        let h = middle(|f| f.h);
        let w = middle(|f| f.w);
        let face = Face { x:x-w/2., y:y-h/2., w,h, frame:seed.frame };
        let movement = group.iter().map(|f| {
            let (fx,fy) = f.center();
            (fx-x).hypot(fy-y) + (h-f.h).abs()*0.5
        }).sum::<f32>() / count as f32;
        let track = Track { face, count, movement };
        if let Some(slot) = tracks.iter_mut().find(|t| near(t.face, face)) {
            if count > slot.count || (count == slot.count && movement < slot.movement) { *slot = track; }
        } else { tracks.push(track); }
    }
    tracks.sort_by_key(|t| std::cmp::Reverse(t.count));
    tracks
}

/// Если сбоку сидят двое, оценивать центр по одному лицу нельзя:
/// разделитель фона между ними тогда выигрывает у общей рамки.
fn people_in(tracks: &[Track], fi: usize, n: usize, bounds: [usize; 4]) -> Face {
    let [l,t,r,b] = bounds.map(|v| v as f32);
    let first = tracks[fi].face;
    let (x,y) = first.center();
    let mut group = first;
    for candidate in tracks {
        let f = candidate.face;
        let (cx,cy) = f.center();
        let span = first.h.max(f.h);
        if candidate.count*2 < n || candidate.movement < 0.3 || first.h.min(f.h) < 0.55*span
            || (cy-y).abs() > 0.8*span || !(0.9*span..=3.5*span).contains(&(cx-x).abs())
            || f.x < l || f.y < t || f.x + f.w > r || f.y + f.h > b { continue; }
        let right = (group.x + group.w).max(f.x + f.w);
        let bottom = (group.y + group.h).max(f.y + f.h);
        group.x = group.x.min(f.x);
        group.y = group.y.min(f.y);
        group.w = right - group.x;
        group.h = bottom - group.y;
    }
    group
}

/// Без явной прямоугольной рамки (например, хромакей) нужна уверенная
/// серия у края кадра. Не принимаем за неё неподвижную аватарку.
fn unframed(tracks: &[Track], n: usize) -> Option<Layout> {
    for t in tracks {
        let f = t.face;
        let (cx,cy) = f.center();
        // Персонажи и маски на хромакее могут распознаваться реже.
        // Для такого случая оставляем узкий кадр у нижнего края.
        if f.y + f.h > H as f32 { continue; }
        let low = cy > H as f32 * 0.75 && cx.min(W as f32-cx) < W as f32 * 0.30
            && t.count * 2 >= n && t.movement >= 1.5 && (22.0..=66.0).contains(&f.h);
        if !low && (t.count * 5 < n*3 || t.movement < 0.55 || !(15.0..=66.0).contains(&f.h)
            || cx.min(W as f32-cx) > W as f32*0.185
            || (cy.min(H as f32-cy) > H as f32*0.34 && cx.min(W as f32-cx) > W as f32*0.14)) { continue; }
        if low && t.count*5 >= n*3 && cx.min(W as f32-cx) > W as f32*0.185 {
            let ct = (cy-f.h).max(0.);
            let width = (H as f32-ct)*1.25;
            let cl = (cx-width*if cx > W as f32*0.5 {0.4} else {0.6}).clamp(0.,W as f32-width);
            return Some(Layout::Split {player:None,cam:[cl as f64/W as f64,ct as f64/H as f64,(cl+width) as f64/W as f64,1.],face:f.rect()});
        }
        let portrait = low && t.count * 5 < n*3;
        let h = (f.h * if portrait {3.4} else {2.7}).clamp(64.,155.);
        let w = (h * if portrait {0.6} else if f.h > 40. {1.06} else {1.48}).min(210.);
        let x0 = (cx-w*0.5).clamp(0.,W as f32-w);
        let y0 = (cy - h * if portrait {0.26} else {0.39}).clamp(0., H as f32-h);
        return Some(Layout::Split {
            player: None,
            cam: [x0 as f64/W as f64, y0 as f64/H as f64, (x0+w) as f64/W as f64, (y0+h) as f64/H as f64],
            face: f.rect(),
        });
    }
    None
}

fn detector() -> Option<Box<dyn rustface::Detector>> {
    static MODEL: &[u8] = include_bytes!("../assets/seeta_fd_frontal_v1.0.bin");
    let model = rustface::read_model(std::io::Cursor::new(MODEL)).ok()?;
    let mut d = rustface::create_detector_with_model(model);
    d.set_min_face_size(20);
    d.set_score_thresh(2.0);
    d.set_pyramid_scale_factor(0.8);
    d.set_slide_window_step(4, 4);
    Some(d)
}

/// Кадр как RGB нужного размера, или None.
fn grab(path: &str, t: f64, w: usize, h: usize) -> Option<Vec<u8>> {
    let size = format!("scale={w}:{h}");
    // Идёт в фоне вместе с проигрывателем. Для одного кадра не нужен
    // пул декодеров и фильтров на все ядра процессора.
    let r = crate::ff::run(&[
        "-v", "error", "-ss", &format!("{t:.2}"), "-threads", "2", "-filter_threads", "2", "-i", path,
        "-frames:v", "1", "-vf", &size, "-f", "rawvideo", "-pix_fmt", "rgb24", "-",
    ]);
    (r.stdout.len() == w * h * 3).then_some(r.stdout)
}

/// Reuses the same face model but searches only the webcam chosen by the user
/// or the existing layout detector. A missing or ambiguous face is not a cut.
pub(crate) fn track_window(path: &str, times: &[f64], bounds: Rect4, stop: &std::sync::atomic::AtomicBool) -> Vec<(f64, Option<Rect4>)> {
    use std::sync::atomic::Ordering;
    let Ok(_ai) = crate::performance::acquire_ai(stop) else {return vec![];};
    let mut model=Finder::new();
    let [x0,y0,x1,y1] = bounds;
    let (left,top,right,bottom) = ((x0*FW as f64) as usize,(y0*FH as f64) as usize,
        ((x1*FW as f64).ceil() as usize).min(FW), ((y1*FH as f64).ceil() as usize).min(FH));
    let (width,height) = (right.saturating_sub(left),bottom.saturating_sub(top));
    if width < 40 || height < 40 { return vec![]; }
    let mut previous: Option<(f64, f64, f64)> = None;
    let mut records = Vec::with_capacity(times.len());
    let mut pixels = Vec::with_capacity(width*height);
    for &at in times {
        if stop.load(Ordering::Relaxed) { return vec![]; }
        let Some(rgb) = grab(path, at, FW, FH) else {
            records.push((at,None));
            continue;
        };
        pixels.clear();
        for row in top..bottom {
            let from = (row*FW + left)*3;
            pixels.extend(rgb[from..from+width*3].chunks_exact(3)
                .map(|p| ((299*p[0] as u32 + 587*p[1] as u32 + 114*p[2] as u32) / 1000) as u8));
        }
        let mut candidates = Vec::new();
        for f in model.find(&pixels,width,height,&||!stop.load(Ordering::Relaxed)) {
            let [l,t,r,b]=f.rect();
            let r=[(left as f64+l*width as f64)/FW as f64,(top as f64+t*height as f64)/FH as f64,
                (left as f64+r*width as f64)/FW as f64,(top as f64+b*height as f64)/FH as f64];
            if r[0] < x0 || r[1] < y0 || r[2] > x1 || r[3] > y1 { continue; }
            let (x,y,h) = ((r[0]+r[2])*0.5,(r[1]+r[3])*0.5,r[3]-r[1]);
            if previous.is_some_and(|(px,py,ph)| !(0.5..=2.0).contains(&(h/ph))
                || (px-x).hypot(py-y) > 0.6*(x1-x0).max(y1-y0)) {
                continue;
            }
            candidates.push(((x,y,h),r));
        }
        // Never jump between two plausible people sharing one webcam frame.
        let found = if candidates.len() == 1 {
            let (identity, rect) = candidates[0];
            previous=Some(identity);
            Some(rect)
        } else { None };
        records.push((at,found));
    }
    records
}

/// Длинные отрезки маски с допуском двух пропущенных точек подряд.
/// Из соседних линий оставляем сильнейшую.
fn lines(rows: usize, cols: usize, at: impl Fn(usize, usize) -> bool, min_len: usize, keep: usize) -> Vec<usize> {
    let mut pos: Vec<(usize, usize)> = vec![];
    for i in 0..rows {
        let (mut best, mut cur, mut gap) = (0, 0, 0);
        for j in 0..cols {
            if at(i, j) {
                cur += 1;
                gap = 0;
            } else {
                gap += 1;
                if gap > 2 { cur = 0; }
            }
            best = best.max(cur);
        }
        if best >= min_len {
            match pos.last_mut() {
                Some(last) if i - last.0 <= 2 => {
                    if best > last.1 {
                        *last = (i, best);
                    }
                }
                _ => pos.push((i, best)),
            }
        }
    }
    // слишком много линий (сложный интерфейс): берём самые длинные
    if pos.len() > keep {
        pos.sort_by(|a, b| b.1.cmp(&a.1));
        pos.truncate(keep);
        pos.sort();
    }
    pos.into_iter().map(|p| p.0).collect()
}

fn pct30(v: &mut [f32]) -> f32 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[(v.len() * 3) / 10]
}

/// Разбирает клип: где вебка.
pub fn analyze(path: &str, dur: f64) -> Layout {
    analyze_while(path, dur, || true)
}

pub fn analyze_while(path: &str, dur: f64, current: impl Fn() -> bool) -> Layout {
    if !crate::store::neural() || !current() || !dur.is_finite() || dur <= 0. { return Layout::Unknown; }
    let Ok(_ai) = crate::performance::acquire_ai_while(&current) else {return Layout::Unknown;};
    let mut det=Finder::new();
    let mut gray: Vec<Vec<f32>> = vec![];
    let mut faces: Vec<Face> = vec![];
    for k in 0..N {
        if !current() || !crate::store::neural() { return Layout::Unknown; }
        let t = dur * (0.05 + 0.9 * k as f64 / (N - 1) as f64);
        let Some(big) = grab(path, t, FW, FH) else { continue };
        if !current() || !crate::store::neural() { return Layout::Unknown; }
        let fi = gray.len();
        // лица на крупном кадре
        let g8: Vec<u8> = big.chunks_exact(3).map(|p| ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8).collect();
        faces.extend(det.find(&g8,FW,FH,&current).into_iter().map(|f| Face{frame:fi,..f}));
        // яркость для краёв: уменьшаем до 640x360 усреднением
        let mut g = vec![0f32; W * H];
        for y in 0..H {
            for x in 0..W {
                let (sx, sy) = (x * FW / W, y * FH / H);
                let mut acc = 0f32;
                for dy in 0..2 {
                    for dx in 0..2 {
                        acc += g8[(sy + dy).min(FH - 1) * FW + (sx + dx).min(FW - 1)] as f32;
                    }
                }
                g[y * W + x] = acc / 4.0;
            }
        }
        gray.push(g);
    }
    if !current() || !crate::store::neural() { return Layout::Unknown; }
    with_player(detect(&gray, &faces), &gray)
}

// Detect a centered video inside a dark browser. Require matching gutters,
// visible transitions on all four sides and agreement across multiple frames.
fn player_bounds(g: &[f32]) -> Option<Rect4> {
    let at = |x: usize,y: usize| g[y*W+x];
    let bg = at(12,H/2);
    if bg>45. || (bg-at(W-13,H/2)).abs()>5. {return None;}
    let changed = |x,y| (at(x,y)-bg).abs()>9.;
    let col = |x| (H/3..H*3/4).step_by(3).filter(|&y|changed(x,y)).count();
    let edge = |right: bool| (0..W/3).find(|&dx|col(if right {W-1-dx} else {dx})>=12);
    let l=edge(false)?;
    let pad=edge(true)?;
    if l<16 || l.abs_diff(pad)>6 {return None;}
    let r=W-pad;
    let row=|y| (W/3..2*W/3).step_by(2).filter(|&x|changed(x,y)).count();
    let t=(6..H/3).rev().find(|&y| row(y)>=22 && (y-5..y).all(|j|row(j)<12))?;
    let b=(H*2/3..H-6).find(|&y| row(y-1)>=22 && (y..y+5).all(|j|row(j)<12))?;
    if (t+b).abs_diff(H)>H/6 || !(1.1..=2.6).contains(&((r-l) as f64/(b-t) as f64)) {return None;}
    Some([l as f64/W as f64,t as f64/H as f64,r as f64/W as f64,b as f64/H as f64])
}

fn with_player(mut layout: Layout, gray: &[Vec<f32>]) -> Layout {
    if let Layout::Split {player, ..} = &mut layout
        && player.is_none() && gray.len()>=4 {
        let bounds:Vec<_>=gray.iter().filter_map(|g|player_bounds(g)).collect();
        if let Some(&v)=bounds.iter().find(|v|bounds.iter().filter(|w|
            v.iter().zip(w.iter()).all(|(a,b)|(a-b).abs()<0.012)).count()*2>gray.len()){
            *player=Some(v);
        }
    }
    layout
}

fn detect(gray: &[Vec<f32>], faces: &[Face]) -> Layout {
    let n = gray.len();
    if n < 4 {
        return Layout::Unknown;
    }
    let need = ((n as f32 * 0.3).ceil() as usize).max(2);
    // В профиль детектор видит человека лишь в моменты, когда он
    // поворачивается к камере. Двух таких наблюдений достаточно только у
    // края и при наличии настоящей рамки, проверяемой ниже.
    let mut tracks = tracks(faces, 2);
    tracks.retain(|t| {
        let (x, y) = t.face.center();
        t.count >= need || (t.movement >= 0.5 && t.face.h >= 18.
            && x.min(W as f32 - x) <= W as f32 * 0.2
            && y.min(H as f32 - y) <= H as f32 * 0.31)
    });
    let has_closeup = || {
        let mut big = [false; N];
        for f in faces {
            if f.h > H as f32 * 0.12 { big[f.frame] = true; }
        }
        big.iter().filter(|&&b| b).count() >= need
    };
    if has_closeup() && tracks.iter().all(|t| t.face.h > H as f32 * 0.34) {
        return Layout::Full;
    }
    // Несколько ведущих в сетке без основного игрового окна.
    // Оставляем общий план, иначе остальные ведущие окажутся за кадром.
    let hosts: Vec<_> = tracks.iter()
        .filter(|t| t.count*10 >= n*7 && t.face.h > H as f32*0.14 && t.movement > 0.55)
        .map(|t| t.face.center()).collect();
    if hosts.len() >= 3 && hosts.iter().any(|&(x,y)| {
        hosts.iter().any(|&(cx,_)| (cx-x).abs() > W as f32*0.32)
            && hosts.iter().any(|&(_,cy)| (cy-y).abs() > H as f32*0.26)
    }) {
        return Layout::Full;
    }
    // устойчивые края: перепад есть почти на всех кадрах (30-й процентиль), с допуском в точку поперёк линии
    let mut hm = vec![0f32; W * H]; // горизонтальные линии
    let mut vm = vec![0f32; W * H]; // вертикальные
    let mut buf = vec![0f32; n];
    for y in 0..H - 1 {
        for x in 0..W - 1 {
            for (i, g) in gray.iter().enumerate() {
                buf[i] = (g[(y + 1) * W + x] - g[y * W + x]).abs();
            }
            hm[y * W + x] = pct30(&mut buf);
            for (i, g) in gray.iter().enumerate() {
                buf[i] = (g[y * W + x + 1] - g[y * W + x]).abs();
            }
            vm[y * W + x] = pct30(&mut buf);
        }
    }
    let wide = |m: &[f32], x: usize, y: usize, horiz: bool| {
        if horiz {
            (y.saturating_sub(1)..=(y + 1).min(H - 1)).any(|yy| m[yy * W + x] > 6.0)
        } else {
            (x.saturating_sub(1)..=(x + 1).min(W - 1)).any(|xx| m[y * W + xx] > 6.0)
        }
    };
    let hmd: Vec<bool> = (0..W * H).map(|i| wide(&hm, i % W, i / W, true)).collect();
    let vmd: Vec<bool> = (0..W * H).map(|i| wide(&vm, i % W, i / W, false)).collect();
    let mut ys = lines(H, W, |y, x| hmd[y * W + x], W * 5 / 100, 60);
    let mut xs = lines(W, H, |x, y| vmd[y * W + x], H * 10 / 100, 60);
    ys.insert(0, 0);
    ys.push(H - 1);
    xs.insert(0, 0);
    xs.push(W - 1);
    ys.dedup();
    xs.dedup();
    // суммы по строкам и столбцам: покрытие стороны прямоугольника за одно вычитание
    let mut ph = vec![0u32; H * (W + 1)];
    for y in 0..H {
        for x in 0..W {
            ph[y * (W + 1) + x + 1] = ph[y * (W + 1) + x] + hmd[y * W + x] as u32;
        }
    }
    let mut pv = vec![0u32; (H + 1) * W];
    for y in 0..H {
        for x in 0..W {
            pv[(y + 1) * W + x] = pv[y * W + x] + vmd[y * W + x] as u32;
        }
    }
    let hcov = |y: usize, x0: usize, x1: usize| (ph[y * (W + 1) + x1] - ph[y * (W + 1) + x0]) as f32 / (x1 - x0).max(1) as f32;
    let vcov = |x: usize, y0: usize, y1: usize| (pv[y1 * W + x] - pv[y0 * W + x]) as f32 / (y1 - y0).max(1) as f32;

    // При съёмке рук или человека в профиль лицо может не определиться.
    // Нужны движение и четыре стороны. Для врезки 16:9 у края достаточно
    // трёх сторон, четвёртая совпадает с краем исходника.
    if tracks.iter().all(|t| t.count < need) && !has_closeup() {
        let mut candidate = None;
        let mut best = 0;
        for &l in &xs {
            for &r in &xs {
                if r < l + W/6 || r > l + W*36/100
                    || l.min(W-1-r) > W/16 { continue; }
                for &t in &ys {
                    let flush = l == 0 || r == W-1;
                    if t == 0 || hcov(t,l,r) < if flush {0.7} else {0.93} { continue; }
                    for &b in &ys {
                        if b >= H-1 || b < t + H/5 || b > t + H*46/100
                            || t.min(H-1-b) > if flush {H/3} else {H/16} || (r-l)*(b-t) <= best
                            || !(1.0..=2.1).contains(&((r-l) as f32/(b-t) as f32))
                            || hcov(b,l,r) < 0.93 || (l>0 && vcov(l,t,b) < 0.93) || (r<W-1 && vcov(r,t,b) < 0.93) { continue; }
                        if flush && (((r-l) as f32 / (b-t) as f32) - 16./9.).abs() > 0.1 { continue; }
                        let (mut changed, mut total) = (0,0);
                        for y in (t+4..b-4).step_by(5) {
                            for x in (l+4..r-4).step_by(5) {
                                let (mut lo,mut hi) = (255f32,0f32);
                                for g in gray {
                                    let v = g[y*W+x];
                                    lo = lo.min(v);
                                    hi = hi.max(v);
                                }
                                changed += (hi-lo > 32.) as usize;
                                total += 1;
                            }
                        }
                        if changed*6 < total || changed*5 > total*4 { continue; }
                        best = (r-l)*(b-t);
                        let cam = [(l+2) as f64/W as f64, (t+2) as f64/H as f64,
                                   r as f64/W as f64, b as f64/H as f64];
                        candidate = Some(Layout::Split { cam, face: cam, player: None });
                    }
                }
            }
        }
        if let Some(layout) = candidate { return layout; }
        if tracks.is_empty() { return Layout::NoCam; }
    }

    // лучший прямоугольник с лицом внутри
    let mut best: Option<(bool, f32, [usize; 4], usize)> = None; // (лицо на половине кадров, оценка, рамка, лучшее лицо)
    for (ai, &x0) in xs.iter().enumerate() {
        for &x1 in &xs[ai + 1..] {
            let w = x1 - x0;
            if w * 100 < W * 7 || w * 100 > W * 62 {
                continue;
            }
            if !tracks.iter().any(|t| t.face.x > x0 as f32 - 3. && t.face.x+t.face.w < x1 as f32+3.) { continue; }
            for (bi, &y0) in ys.iter().enumerate() {
                for &y1 in &ys[bi + 1..] {
                    let h = y1 - y0;
                    if h * 100 < H * 12 || h * 100 > H * 75 {
                        continue;
                    }
                    let asp = (w as f32 / W as f32 * 16.0) / (h as f32 / H as f32 * 9.0);
                    if !(0.55..=3.0).contains(&asp) {
                        continue;
                    }
                    let area = (w * h) as f32 / (W * H) as f32;
                    if area > 0.45 {
                        continue;
                    }
                    // Должно помещаться всё лицо, а не только его центр.
                    let Some(fi) = tracks.iter().position(|t| {
                        let f=t.face;
                        f.x >= x0 as f32-2. && f.x+f.w <= x1 as f32+2. &&
                        f.y >= y0 as f32-2. && f.y+f.h <= y1 as f32+2. &&
                        f.h < h as f32*0.8 && f.h > h as f32*0.11 &&
                        f.h < H as f32*0.34
                    }) else { continue; };
                    let t = tracks[fi];
                    let sides = [
                        (y0 == 0, hcov(y0, x0, x1)),
                        (y1 == H - 1, hcov(y1, x0, x1)),
                        (x0 == 0, vcov(x0, y0, y1)),
                        (x1 == W - 1, vcov(x1, y0, y1)),
                    ];
                    let mut count=0;
                    let mut sum=0.;
                    let mut weakest=1.0f32;
                    for (outer, strength) in sides {
                        if outer { continue; }
                        count+=1;
                        weakest=weakest.min(strength);
                        sum+=strength;
                    }
                    if count < 2 || weakest < 0.46 {
                        continue;
                    }
                    let b = sum/count as f32;
                    if b < 0.55 {
                        continue;
                    }
                    // вебку почти всегда ставят к краю или в угол кадра; окна с лицами в середине (видеозвонок, ролик) – реже
                    let edge = ((x0.min(W - 1 - x1)) as f32 / W as f32).min((y0.min(H - 1 - y1)) as f32 / H as f32);
                    let near = if edge < 0.05 { 0.25 } else if edge < 0.12 { 0.1 } else { 0.0 };
                    // стороны на чужих линиях: линия продолжается за углом рамки (интерфейс, рамка игры, линии из видео)
                    let (exw, exh) = (w * 15 / 100 + 1, h * 15 / 100 + 1);
                    let past_h = |y: usize| {
                        let l = if x0 > 2 { hcov(y, x0.saturating_sub(exw), x0 - 2) } else { 0.0 };
                        let r = if x1 + 2 < W { hcov(y, x1 + 2, (x1 + exw).min(W - 1)) } else { 0.0 };
                        l.max(r)
                    };
                    let past_v = |x: usize| {
                        let t = if y0 > 2 { vcov(x, y0.saturating_sub(exh), y0 - 2) } else { 0.0 };
                        let d = if y1 + 2 < H { vcov(x, y1 + 2, (y1 + exh).min(H - 1)) } else { 0.0 };
                        t.max(d)
                    };
                    let foreign = [(y0 != 0, past_h(y0)), (y1 != H - 1, past_h(y1)), (x0 != 0, past_v(x0)), (x1 != W - 1, past_v(x1))]
                        .iter()
                        .filter(|(real, e)| *real && *e > 0.6)
                        .count() as f32;
                    // Устойчивая рамка у края предпочтительнее рамки видео в центре.
                    // Большой прямоугольник интерфейса не должен побеждать за счёт площади.
                    let group = people_in(&tracks, fi, n, [x0, y0, x1, y1]);
                    let (cx,cy) = group.center();
                    let off_x = ((cx - x0 as f32)/w as f32 - 0.5).abs();
                    let off_y = ((cy - y0 as f32)/h as f32 - 0.4).abs();
                    let framing = (group.h / h as f32 - 0.34).abs();
                    let score = 0.85*b + 0.15*weakest + 0.055*count as f32 + 0.35*area + near - 0.17*foreign
                        + 0.24*(t.count as f32/n as f32) - 0.45*off_x - 0.35*off_y
                        + if group.w > t.face.w*1.5 { 0.18 } else { 0. }
                        - 0.24*framing - if t.movement < 0.22 { 0.32 } else { 0.0 };
                    let half = t.count * 2 >= n;
                    if score < 0.79 || (!half && (b < 0.74 || edge>0.14)) { continue; }
                    let better = match &best {
                        None => true,
                        Some((bh, bs, _, _)) => (half, score) > (*bh, *bs),
                    };
                    if better {
                        best = Some((half, score, [x0, y0, x1, y1], fi));
                    }
                }
            }
        }
    }
    // Устойчивую вебку не отменяют крупные лица из игры или второго окна.
    // Статичная аватарка на фоне полноценного крупного плана — исключение.
    if let Some((half, _, bounds @ [l, top, r, bottom], fi)) = best {
        // Полки, узор и края картины за ведущим могут сложиться в ложное
        // окно. Проверяем покрытие сторон до уточнения краёв, пока маски
        // и координаты ещё принадлежат одному и тому же прямоугольнику.
        let face = tracks[fi].face;
        let (x, y) = face.center();
        if half && face.h > H as f32 * 0.22
            && (x - W as f32 * 0.5).abs() < W as f32 * 0.18
            && (y - H as f32 * 0.5).abs() < H as f32 * 0.22
        {
            // Реальную боковую врезку, двух ведущих и окно с хотя бы
            // одной чёткой внутренней границей эта отсечка не затрагивает.
            let weak_portrait = (bottom - top) * 100 > H * 65
                && l > 0 && r < W - 1
                && (x - (l + r) as f32 * 0.5).abs() > (r - l) as f32 * 0.15
                && vcov(l, top, bottom).max(vcov(r, top, bottom)) < 0.70
                && (top == 0 || hcov(top, l, r) < 0.70)
                && (bottom == H - 1 || hcov(bottom, l, r) < 0.70)
                && people_in(&tracks, fi, n, bounds).w <= face.w * 1.5;
            if r - l > W * 45 / 100 || weak_portrait {
                return Layout::Full;
            }
        }
        if (!half || tracks[fi].movement < 0.22) && tracks.iter().any(|t|
            t.face.h > H as f32*0.20 && t.count*2 >= n && t.movement>0.55) {
            return Layout::Full;
        }
    }
    if let Some((_, score, [mut x0, mut y0, mut x1, mut y1], fi)) = best {
        // сторона на краю кадра или на чужой линии (она тянется дальше вебки: строка интерфейса, рамка игры)
        // переезжает внутрь на ближайшую линию, которая кончается вместе с вебкой. Не глубже 12% и не за лицо
        let f = people_in(&tracks, fi, n, [x0, y0, x1, y1]);
        let (fx0, fy0, fx1, fy1) = (f.x as usize, f.y as usize, (f.x + f.w) as usize, (f.y + f.h) as usize);
        let (w, h) = (x1 - x0, y1 - y0);
        if score < 1.05 && h > w && f.center().1 - y0 as f32 > h as f32*0.54 {
            if let Some(layout) = unframed(&tracks[fi..=fi], n) { return layout; }
        }
        let (dx, dy) = (w * 12 / 100 + 2, h * 12 / 100 + 2);
        let (ex, ey) = (w * 15 / 100 + 1, h * 15 / 100 + 1);
        // насколько линия продолжается за углами рамки
        let ext_h = |y: usize, a: usize, b: usize| {
            let l = if a > 2 { hcov(y, a.saturating_sub(ex), a - 2) } else { 0.0 };
            let r = if b + 2 < W { hcov(y, b + 2, (b + ex).min(W - 1)) } else { 0.0 };
            l.max(r)
        };
        let ext_v = |x: usize, a: usize, b: usize| {
            let t = if a > 2 { vcov(x, a.saturating_sub(ey), a - 2) } else { 0.0 };
            let d = if b + 2 < H { vcov(x, b + 2, (b + ey).min(H - 1)) } else { 0.0 };
            t.max(d)
        };
        let own_h = |y: usize, a: usize, b: usize| hcov(y, a + (b - a) / 10, b - (b - a) / 10) >= 0.55 && ext_h(y, a, b) < 0.5;
        let own_v = |x: usize, a: usize, b: usize| vcov(x, a + (b - a) / 10, b - (b - a) / 10) >= 0.55 && ext_v(x, a, b) < 0.5;
        let group = f.w > tracks[fi].face.w*1.5;
        if !group && (y0 == 0 || ext_h(y0, x0, x1) > 0.6) {
            if let Some(y) = (y0 + 3..=(y0 + dy).min(fy0.saturating_sub(1))).find(|&y| own_h(y, x0, x1)) {
                y0 = y;
            }
        }
        if y1 == H - 1 || ext_h(y1, x0, x1) > 0.6 {
            if let Some(y) = ((y1.saturating_sub(dy)).max(fy1 + 1)..y1.saturating_sub(2)).rev().find(|&y| own_h(y, x0, x1)) {
                y1 = y;
            }
        }
        if !group && (x0 == 0 || ext_v(x0, y0, y1) > 0.6) {
            if let Some(x) = (x0 + 3..=(x0 + dx).min(fx0.saturating_sub(1))).find(|&x| own_v(x, y0, y1)) {
                x0 = x;
            }
        }
        if x1 == W - 1 || ext_v(x1, y0, y1) > 0.6 {
            if let Some(x) = ((x1.saturating_sub(dx)).max(fx1 + 1)..x1.saturating_sub(2)).rev().find(|&x| own_v(x, y0, y1)) {
                x1 = x;
            }
        }
        // Крупные элементы интерфейса (миникарта, плашка с именем) иногда
        // примыкают к камере. Уточняем сторону по локальному пику перепада.
        // В отличие от глобального списка линий, тут не нужен высокий ранг
        // среди всех линий игры. Контур всё ещё должен охватывать лицо.
        let (cx,cy) = f.center();
        let edge = |from:usize, to:usize, a:usize, b:usize, horiz:bool, min:f32| {
            let mut best = None;
            let mut quality = min;
            if b <= a { return best; }
            for k in from..to {
                let mut strength = 0.;
                for j in a..b {
                    let delta = if horiz {hm[k*W+j]} else {vm[j*W+k]};
                    strength += (delta/20.).min(1.0);
                }
                strength /= (b-a) as f32;
                let coverage = if horiz {hcov(k,a,b)} else {vcov(k,a,b)};
                let s = 0.6*coverage+0.4*strength;
                if s > quality {
                    best = Some(k+1);
                    quality = s;
                }
            }
            best
        };
        let width = x1-x0;
        if cx-x0 as f32 > width as f32 * 0.645 {
            let guess = (2.*cx-x1 as f32) as usize;
            let lo = guess.saturating_sub(width/8).max(x0+5);
            let hi = (guess+width/8).min(fx0.saturating_sub(3));
            if let Some(k) = edge(lo,hi,y0,y1,false,0.87) {x0=k;}
        } else if (cx-x0 as f32) < width as f32 * 0.355 {
            let guess = (2.*cx-x0 as f32) as usize;
            let lo = guess.saturating_sub(width/8).max(fx1+3);
            let hi = (guess+width/8).min(x1.saturating_sub(5));
            if let Some(k) = edge(lo,hi,y0,y1,false,0.87) {x1=k;}
        }
        // Под вебкой часто стоит плашка. Отделяем её только при сильной
        // границе на высоте 16:9 и достаточном запасе под лицом.
        if !group && (1.25..1.55).contains(&((x1-x0) as f32/(y1-y0) as f32)) {
            let guess=y0+(x1-x0)*9/16;
            let lo=guess.saturating_sub(4).max(fy1+(f.h*0.55) as usize);
            if let Some(k)=edge(lo,(guess+5).min(y1),x0,x1,true,0.82) {y1=k;}
        }
        let height = y1-y0;
        let (a,b) = (x0+(x1-x0)/12, x1-(x1-x0)/12);
        if height > 130 && (cy-y0 as f32) > height as f32*0.36 {
            if let Some(k) = edge(y0+7,(y0+height/8).min(fy0.saturating_sub(4)),a,b,true,0.94) {y0=k;}
        }
        if y1 == H-1 || height > 130 {
            let top = if y1 == H-1 { y1-height/3 } else { y1-height/8 };
            let lo = top.max(fy1+(f.h*0.25) as usize);
            let min = if y1==H-1 && height<130 {0.57} else {0.87};
            if let Some(k) = edge(lo,y1.saturating_sub(6),a,b,true,min) {
                y1=k;
            } else if y1==H-1 {
                // Низ тёмной вебки часто сливается с игрой. Более слабый
                // перепад годится только около обычной пропорции 16:9.
                let limit = y0 + (x1-x0)*9/16;
                let margin = ((x1-x0)/35).max(3);
                let start = lo.max(limit.saturating_sub(margin));
                let end = (limit+margin+1).min(y1.saturating_sub(6));
                if let Some(k) = edge(start,end,a,b,true,0.46) {y1=k;}
            }
        }
        // В пределах двух точек находим точную границу вместо края утолщённой маски.
        if x0>0 {x0=edge(x0.saturating_sub(2),(x0+3).min(W-1),y0,y1,false,0.3).unwrap_or(x0+1);}
        if x1<W-1 {x1=edge(x1.saturating_sub(2),(x1+3).min(W-1),y0,y1,false,0.3).unwrap_or(x1+1);}
        if y0>0 {y0=edge(y0.saturating_sub(2),(y0+3).min(H-1),x0,x1,true,0.3).unwrap_or(y0+1);}
        if y1<H-1 {y1=edge(y1.saturating_sub(2),(y1+3).min(H-1),x0,x1,true,0.3).unwrap_or(y1+1);}
        // У хромакея за границу иногда принимается верх бровей или
        // очков. Если контур слабый, оставляем запас на макушке.
        if score < 1.1 && f.y - (y0 as f32) < f.h * 0.2 && tracks[fi].count*2 >= n {
            y0 = (f.y - f.h * 0.55).max(0.) as usize;
        }
        // рамка по внутренней стороне границы: сама линия в кадр не попадает
        let (x0, y0) = (if x0 == 0 { 0 } else { x0 + 1 }, if y0 == 0 { 0 } else { y0 + 1 });
        let (x1, y1) = (if x1 == W - 1 { W } else { x1.saturating_sub(1) }, if y1 == H - 1 { H } else { y1.saturating_sub(1) });
        return Layout::Split {
            player: None,
            cam: [x0 as f64 / W as f64, y0 as f64 / H as f64, x1 as f64 / W as f64, y1 as f64 / H as f64],
            face: f.rect(),
        };
    }
    unframed(&tracks, n).unwrap_or_else(|| {
        if has_closeup() { Layout::Full }
        else if tracks.iter().all(|t| t.count < need) { Layout::NoCam }
        else { Layout::Unknown }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{Edit, FrameShape, Src};

    fn assert_separate(cam: Rect4, game: Rect4) {
        assert!(game[0] >= cam[2] || game[2] <= cam[0] || game[1] >= cam[3] || game[3] <= cam[1],
            "Камера {cam:?} попала в игру {game:?}");
    }

    #[test]
    fn closeup_ignores_broken_background_lines_but_keeps_camera_edges() {
        // A textured background covers 60% of each possible seam. A true
        // inset with the same proportions also has a clean horizontal edge.
        for (center, crisp, second, full) in [
            (305., false, false, true),
            (305., true,  false, false),
            (244., false, false, false),
            (305., false, true,  false),
        ] {
            let mut background = vec![40.; W * H];
            for y in 0..264 {
                if y % 5 < 3 {
                    background[y * W + 105] = 90.;
                    background[y * W + 382] = 90.;
                }
            }
            for x in 105..=382 {
                if crisp || x % 5 < 3 { background[264 * W + x] = 90.; }
            }
            let mut faces = Vec::new();
            for frame in 0..N {
                let shift = (frame % 3) as f32 - 1.;
                faces.push(Face { frame, x: center - 54. + shift, y: 76., w: 108., h: 108. });
                if second {
                    faces.push(Face { frame, x: 127. + shift, y: 78., w: 100., h: 100. });
                }
            }
            let layout = detect(&vec![background; N], &faces);
            let case = format!("center={center} crisp={crisp} second={second} {layout:?}");
            if full { assert_eq!(layout, Layout::Full, "{case}"); }
            else { assert!(matches!(layout, Layout::Split { .. }), "{case}"); }
        }
    }

    #[test]
    fn dark_border_survives_two_missing_frames_and_larger_game_face() {
        for [left, top, right, bottom] in [[0, 190, 132, 264], [420, 220, 590, 315], [482, 12, 638, 98]] {
            let mut gray = vec![vec![20.; W * H]; N];
            let mut faces = Vec::new();
            for (frame, g) in gray.iter_mut().enumerate() {
                let shift = (frame % 3) as f32 - 1.;
                faces.push(Face { frame, x: 254. + shift, y: 120., w: 105., h: 105. });
                if matches!(frame, 2 | 5) { continue; }
                for y in top..bottom {
                    g[y*W + left..y*W + right].fill(28.);
                }
                let x = (left + right) as f32 * 0.5 - 13. + shift;
                let y = top as f32 + 0.40 * (bottom - top) as f32 - 13.;
                faces.push(Face { frame, x, y, w: 26., h: 26. });
            }
            let layout = detect(&gray, &faces);
            let Layout::Split { cam, .. } = layout else { panic!("Ожидалась врезка, получено {layout:?}") };
            for (i, px) in [left, top, right, bottom].into_iter().enumerate() {
                let dim = if i % 2 == 0 { W } else { H };
                assert!((cam[i] * dim as f64 - px as f64).abs() <= 3., "Граница {i}: {cam:?}");
            }
            let mut edit = Edit::default();
            edit.apply_layout(&layout);
            assert_eq!(edit.rects[0].rect, cam);
            assert_separate(cam, edit.rects[1].rect);
            let view = edit.regions(1080., 1920.);
            assert_eq!(view.len(), 2);
            assert_eq!(view[0].0[3], view[1].0[1]);
        }
    }

    #[test]
    fn game_region_excludes_entire_camera_even_when_centered() {
        for cam in [[0., 0., 0.38, 0.44], [0.62, 0.4, 1., 1.], [0.26, 0.3, 0.78, 0.74]] {
            for ratio in [0.36, 0.65, 1.2] {
                let game = game_region(cam, ratio, (1920, 1080));
                assert_separate(cam, game);
                assert!(game.iter().all(|v| (0.0..=1.0).contains(v)));
                assert!(((game[2]-game[0])/(game[3]-game[1]) - ratio).abs() < 1e-8);
            }
        }
    }

    #[test]
    fn tall_camera_protects_face_and_preserves_shape_and_join() {
        let cam = [0.80, 0.10, 0.92, 0.62];
        let face = [0.81, 0.25, 0.91, 0.42];
        let mut edit = Edit::default();
        edit.mode = "split".into();
        edit.rects[0].shape = FrameShape::Circle;
        edit.apply_layout(&Layout::Split { cam, face, player: None });
        assert_eq!(edit.frame_shape(0), FrameShape::Circle);
        assert!(edit.rects[0].free);
        assert_eq!(edit.rects[0].rect, cam);
        assert_separate(cam, edit.rects[1].rect);
        let frames: Vec<_> = edit.regions(1080., 1920.).into_iter()
            .filter_map(|(dst, src)| matches!(src, Src::Frame(_)).then_some(dst)).collect();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0][3], frames[1][1]);
    }

    #[test]
    fn two_hosts_share_a_camera_and_three_in_a_grid_keep_the_full_view() {
        let mut gray = vec![vec![16.; W*H]; N];
        let mut faces = Vec::new();
        for (frame, g) in gray.iter_mut().enumerate() {
            for y in 0..134 {
                g[y*W+460..y*W+557].fill(72.);
                g[y*W+557..(y+1)*W].fill(113.);
            }
            for x in [490., 565.] {
                faces.push(Face { frame, x: x + (frame%4) as f32, y: 35., w: 32., h: 32. });
            }
        }
        let Layout::Split { cam, face, .. } = detect(&gray, &faces) else { panic!("Ожидалась общая камера") };
        assert!(cam[0] < 0.73 && cam[2] > 0.99);
        assert!(face[0] < 0.78 && face[2] > 0.93);
        faces.clear();
        for frame in 0..N {
            for (x,y) in [(150., 50.), (408., 70.), (290., 210.)] {
                faces.push(Face { frame, x: x + (frame%4) as f32, y, w: 60., h: 60. });
            }
        }
        assert_eq!(detect(&gray, &faces), Layout::Full);
    }

    #[test]
    fn static_panel_is_not_a_hand_camera() {
        let mut gray = vec![vec![16.; W*H]; N];
        for g in &mut gray {
            for y in 12..152 { g[y*W+8..y*W+184].fill(100.); }
        }
        assert_eq!(detect(&gray, &[]), Layout::NoCam);
        for g in &mut gray[4..7] {
            for y in 58..145 { g[y*W+46..y*W+144].fill(215.); }
        }
        let Layout::Split { cam, .. } = detect(&gray, &[]) else { panic!("Ожидалась камера на руки") };
        assert!(cam[0] < 0.03 && cam[1] < 0.05 && cam[2] > 0.28 && cam[3] > 0.4);
    }

    #[test]
    fn cancelled_job_skips_decode() {
        assert_eq!(analyze_while("", 5., || false), Layout::Unknown);
    }

    #[test]
    fn sparse_detections_do_not_count_repeated_faces_in_one_frame() {
        let gray = vec![vec![0.; W * H]; N];
        let face = Face { frame: 0, x: 230., y: 92., w: 150., h: 150. };
        assert_eq!(detect(&gray[..3], &[]), Layout::Unknown);
        assert_eq!(detect(&gray, &[]), Layout::NoCam);
        assert_eq!(detect(&gray, &[face; N]), Layout::NoCam);
        let faces: Vec<_> = (0..N).map(|frame| Face { frame, ..face }).collect();
        assert_eq!(detect(&gray, &faces), Layout::Full);
    }
}

#[test]
fn webcam_player_ignores_browser_and_small_badge() {
    let mut g=vec![14.;W*H];
    for y in 0..28 {g[y*W..y*W+W].fill(60.);}
    for y in 38..70 {g[y*W+410..y*W+464].fill(170.);}
    for y in 61..318 {g[y*W+110..y*W+530].fill(95.);}
    assert_eq!(player_bounds(&g), Some([110./640.,61./360.,530./640.,318./360.]));
    assert_eq!(player_bounds(&vec![14.;W*H]),None);
    assert_eq!(player_bounds(&vec![95.;W*H]),None);
}
