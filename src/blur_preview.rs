//! Размытие по порядку дорожек. На CPU собираем только
//! выбранные фрагменты уже декодированных кадров, без чтения пикселей с экрана.
use crate::edit::{Edit, FrameShape, Src};
use crate::frame_ui;
use crate::edit::studio::privacy::Style as PrivacyStyle;
use egui::{Color32, ColorImage, Painter, Rect, TextureHandle, TextureOptions, pos2, vec2};
use std::sync::Arc;

type Frame = (usize, usize, Vec<u8>);
type Pixel = [u8; 3];

/// Порядок снизу вверх. Положение рисунка задано в экранных координатах egui.
#[derive(Clone)]
pub enum Op {
    Image { rect: Rect, rgba: Arc<image::RgbaImage>, alpha: f32 },
    Region(usize),
    RegionAt(usize,f64),
    Privacy([f64;4],PrivacyStyle,f64),
    Full,
}

struct Overlay {
    dst: Rect,
    rgba: Arc<image::RgbaImage>,
    alpha: f32,
}

impl PartialEq for Overlay {
    fn eq(&self, other: &Self) -> bool {
        // Пока план хранит Arc, его изображение не может измениться на месте.
        // Не сравниваем все пиксели на каждом обновлении интерфейса.
        self.dst == other.dst && self.alpha == other.alpha && Arc::ptr_eq(&self.rgba, &other.rgba)
    }
}

#[derive(PartialEq)]
enum Step {
    Image(Overlay),
    Blur(usize),
    Skip,
}

#[derive(Default)]
pub struct BlurPreview {
    key: Option<Plan>,
    textures: Vec<TextureHandle>,
}

#[derive(PartialEq)]
struct Plan {
    canvas: (u32, u32),
    layers: Vec<Layer>,
    steps: Vec<Step>,
    patches: Vec<Patch>,
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Frame,
    Stock,
    Background { mirror: bool },
}

#[derive(PartialEq)]
struct Layer {
    dst: Rect,
    uv: Rect,
    shape: FrameShape,
    src: Source,
}

#[derive(Clone, Copy, PartialEq)]
struct Patch {
    op_index: usize,
    style: PrivacyStyle,
    feather: Option<(Rect,f32)>,
    dst: Rect,
    size: [usize; 2],
    radius: usize,
}

fn rect([l,t,r,b]: [f32;4]) -> Rect {
    Rect::from_min_max(pos2(l,t),pos2(r,b))
}

fn valid(f: &Frame) -> bool {
    f.0 > 0 && f.1 > 0 && f.0.checked_mul(f.1).and_then(|n|n.checked_mul(3)) == Some(f.2.len())
}

impl Plan {
    #[cfg(test)]
    fn new(edit: &Edit, frame: &Frame, active: &[usize], density: f32) -> Self {
        let ops: Vec<_> = active.iter().copied().map(Op::Region).collect();
        Self::ordered(edit,frame,rect([0.,0.,1.,1.]),&ops,density)
    }

    #[cfg(test)]
    fn ordered(edit: &Edit, frame: &Frame, screen: Rect, ops: &[Op], density: f32) -> Self {
        Self::ordered_at(edit,frame,screen,ops,density,None)
    }

    fn ordered_at(edit: &Edit, frame: &Frame, screen: Rect, ops: &[Op], density: f32, source_at:Option<f64>) -> Self {
        let (w,h) = edit.out_size();
        let canvas = rect([0.,0.,w as f32,h as f32]);
        let factor = canvas.size()/screen.size();
        let project = |pt:egui::Pos2| ((pt-screen.min)*factor).to_pos2();
        let mut steps = Vec::with_capacity(ops.len());
        let mut patches = vec![];
        let mut area = 0.0;
        for (op_index,op) in ops.iter().enumerate() {
            // Сохраняем исходную нумерацию и при пустой области между слоями.
            steps.push(Step::Skip);
            let mut style=PrivacyStyle::Blur;
            let (dst,radius,feather) = match op {
                Op::Image{rect,rgba,alpha} => {
                    if !rect.is_finite() || !rect.is_positive() || !rect.intersects(screen)
                        || rgba.width()==0 || rgba.height()==0 || !alpha.is_finite() || *alpha<=0. {
                        continue;
                    }
                    // Не обрезаем dst краем кадра, иначе слетают UV у въезжающего баннера.
                    let dst=Rect::from_min_max(project(rect.min),project(rect.max));
                    if dst.is_positive() && dst.is_finite() {
                        steps[op_index]=Step::Image(Overlay{dst,rgba:Arc::clone(rgba),alpha:alpha.min(1.)});
                    }
                    continue;
                }
                Op::Region(idx)|Op::RegionAt(idx,_) => {
                    let source=source_at.unwrap_or(edit.a);
                    let clock=match op{Op::RegionAt(_,at)=>*at,_=>edit.mapped_time(source-edit.a)};
                    let Some(blur) = edit.animated_blur(*idx,source,clock) else { continue };
                    let Some((bounds,pad)) = blur.patch(w,h) else { continue };
                    let feather = (pad>0).then(|| (rect(blur.pixel_rect(w,h).unwrap().map(|v|v as f32)),pad as f32));
                    (rect(bounds.map(|v| v as f32)),blur.radius(w,h) as usize,feather)
                }
                Op::Privacy([l,t,r,b],effect,strength)=>{
                    style=*effect;
                    let roi=rect([(*l*w as f64).floor() as f32-1.,(*t*h as f64).floor() as f32-1.,(*r*w as f64).ceil() as f32+1.,(*b*h as f64).ceil() as f32+1.]).intersect(canvas);
                    if !roi.is_positive(){continue}
                    let radius=(*strength*w.min(h) as f64/1800.).round() as usize;
                    (roi,radius.max(1),None)
                }
                Op::Full => (canvas,26,None),
            };
            area += dst.area();
            steps[op_index]=Step::Blur(patches.len());
            patches.push(Patch {op_index,style,feather,dst,size:[0,0],radius});
        }
        // Единый масштаб у пересекающихся областей. Бюджет даже для 4K
        // зависит от размера окна, а не от разрешения сохранённого файла.
        let scale = (density * 1.5).clamp(0.01,1.0).min((160_000.0/area.max(1.0)).sqrt());
        for p in &mut patches {
            let k = scale.min(1024.0 / p.dst.width().max(p.dst.height()));
            let size = p.dst.size()*k;
            p.size = [size.x.round().max(2.) as usize, size.y.round().max(2.) as usize];
            p.radius = ((p.radius as f32*k).round() as usize).clamp(1,p.size[0].min(p.size[1])/2);
        }

        let mut layers = vec![];
        let mut index = 0;
        let prepared=source_at.is_some() && edit.studio.needs_frames();
        let regions = match source_at {
            Some(_) if prepared=>vec![([0.,0.,w as f32,h as f32],Src::Frame([0.,0.,1.,1.]))],
            Some(at) => edit.regions_at(w as f32,h as f32,at),
            None => edit.regions(w as f32,h as f32),
        };
        let shape_at=|i| source_at.map_or_else(||edit.frame_shape(i),|at|edit.shape_at(i,at));
        for (box_,src) in regions {
            let mut dst = rect(box_);
            let shape = if prepared{FrameShape::Rect}else{shape_at(index)};
            let (src,uv,shape) = match src {
                Src::Black => continue,
                Src::Stock(uv) => (Source::Stock,rect(uv),FrameShape::Rect),
                Src::Backdrop(i,uv) => (Source::Background {mirror:true},rect(uv),shape_at(i)),
                Src::Mirror(uv) => (Source::Background {mirror:true},rect(uv),shape),
                Src::Blur => (Source::Background {mirror:false},
                    rect(source_at.map_or(edit.crop,|at|edit.crop_at(at)).unwrap_or([0.,0.,1.,1.]).map(|v|v as f32)),shape),
                Src::Frame(uv) => {
                    index += 1;
                    let mut uv = rect(uv);
                    if let Some(a) = shape.mask_aspect() {
                        dst = frame_ui::bounds(dst,shape);
                        uv = frame_ui::crop_uv(uv,frame.0 as f32/frame.1 as f32,a);
                    }
                    (Source::Frame,uv,shape)
                }
            };
            if dst.is_positive() && patches.iter().any(|p|dst.intersects(p.dst)) {
                layers.push(Layer {dst,uv,shape,src});
            }
        }
        Self {canvas:(w,h),layers,steps,patches}
    }
}

// Координаты центров пикселей, как при TextureOptions::LINEAR.
fn sample(rgb: &[u8], w: usize, h: usize, x: f32, y: f32) -> Pixel {
    let x = (x*w as f32 - 0.5).clamp(0.,(w-1) as f32);
    let y = (y*h as f32 - 0.5).clamp(0.,(h-1) as f32);
    let (a,b) = (x as usize,y as usize);
    let (tx,ty) = (x-a as f32,y-b as f32);
    let left = (b*w+a)*3;
    let right = left+if a+1<w {3} else {0};
    let dy = if b+1<h {w*3} else {0};
    std::array::from_fn(|i| {
        let row = |j:usize| rgb[left+j] as f32*(1.-tx)+rgb[right+j] as f32*tx;
        (row(i)*(1.-ty)+row(i+dy)*ty+0.5) as u8
    })
}

impl Overlay {
    // Линейная фильтрация после умножения на альфу. Цвет полностью
    // прозрачного пикселя не должен давать ореол по краям надписей.
    fn over(&self, x: f32, y: f32, base: Pixel) -> Pixel {
        let w = self.rgba.width() as usize;
        let h = self.rgba.height() as usize;
        let x = (x*w as f32 - 0.5).clamp(0.,(w-1) as f32);
        let y = (y*h as f32 - 0.5).clamp(0.,(h-1) as f32);
        let (a,b) = (x as usize,y as usize);
        let (tx,ty) = (x-a as f32,y-b as f32);
        let left = (b*w+a)*4;
        let right = left+if a+1<w {4} else {0};
        let dy = if b+1<h {w*4} else {0};
        let data = self.rgba.as_raw();
        let mut out = [0.0;3];
        let mut remaining = 1.0;
        for (offset,weight) in [
            (left,(1.-tx)*(1.-ty)), (right,tx*(1.-ty)),
            (left+dy,(1.-tx)*ty), (right+dy,tx*ty),
        ] {
            let amount = data[offset+3] as f32 * (self.alpha/255.) * weight;
            remaining -= amount;
            for c in 0..3 {out[c] += data[offset+c] as f32*amount;}
        }
        std::array::from_fn(|c| (out[c]+remaining*base[c] as f32+0.5) as u8)
    }
}

fn inside(shape: FrameShape, dst: Rect, x: f32, y: f32) -> bool {
    if shape == FrameShape::Rect {return true;}
    if let Some(pct) = shape.rounded_pct() {
        let r = dst.width().min(dst.height()) * pct as f32 / 100.;
        let dx = (r - x.min(1.-x)*dst.width()).max(0.);
        let dy = (r - y.min(1.-y)*dst.height()).max(0.);
        dx*dx+dy*dy <= r*r
    } else {
        (x-0.5)*(x-0.5)+(y-0.5)*(y-0.5) <= 0.25
    }
}

// Проходим только пересечение слоя и области, сохраняя исходные UV слоя.
fn overlay(p: Patch, pixels: &mut [Pixel], dst: Rect, mut color: impl FnMut(f32,f32,Pixel)->Option<Pixel>) {
    let overlap = p.dst.intersect(dst);
    if !overlap.is_positive() {return;}
    let [w,h] = p.size;
    let step = p.dst.size()/vec2(w as f32,h as f32);
    let start = (overlap.min - p.dst.min)/step;
    let end = (overlap.max - p.dst.min)/step;
    let edge = |v:f32| (v-0.5).ceil() as usize;
    for j in edge(start.y)..edge(end.y).min(h) {
        let y = (p.dst.top()+(j as f32+0.5)*step.y-dst.top())/dst.height();
        for i in edge(start.x)..edge(end.x).min(w) {
            let x = (p.dst.left()+(i as f32+0.5)*step.x-dst.left())/dst.width();
            if let Some(c) = color(x,y,pixels[j*w+i]) { pixels[j*w+i] = c; }
        }
    }
}

// Скользящая сумма с отражением на границе выбранной области. Каждый проход
// имеет линейную стоимость даже при максимальном радиусе.
fn pass(src: &[Pixel], dst: &mut [Pixel], line: usize, stride: usize, radius: usize) {
    let count = (2*radius+1) as u32;
    for j in 0..src.len()/line {
        let base = if stride==1 {j*line} else {j};
        let at = |i:usize| src[base+i*stride];
        let mut sum = at(radius).map(u32::from);
        for i in 0..radius {
            let px = at(i);
            for c in 0..3 {sum[c] += 2*px[c] as u32;}
        }
        for i in 0..line {
            dst[base+i*stride] = sum.map(|v| ((v+count/2)/count) as u8);
            let remove = at(if i<radius {radius-1-i} else {i-radius});
            let add = at(if i+radius+1>=line {2*line-2-i-radius} else {i+radius+1});
            for c in 0..3 {sum[c] = sum[c]+add[c] as u32-remove[c] as u32;}
        }
    }
}

fn composite(plan: &Plan, frame: &Frame, stock: Option<&Frame>) -> Vec<Vec<Pixel>> {
    let mut images: Vec<Vec<Pixel>> = Vec::new();
    let mut backgrounds = vec![None;plan.layers.len()];
    let mut temp = Vec::new();
    for &p in &plan.patches {
        let [w,h] = p.size;
        let mut pixels = vec![[0;3];w*h];
        for (i,layer) in plan.layers.iter().enumerate() {
            if !layer.dst.intersects(p.dst) {continue;}
            let uv = layer.uv;
            match layer.src {
                Source::Background {mirror} => {
                    // Если область целиком закрыта передним слоем, фон в ней не нужен.
                    if plan.layers.get(i+1).is_some_and(|fg| fg.src==Source::Frame &&
                        fg.shape==FrameShape::Rect && fg.dst.contains_rect(p.dst)) {continue;}
                    let bg = backgrounds[i].get_or_insert_with(|| frame_ui::backdrop_rgb(frame,
                        [uv.left(),uv.top(),uv.right(),uv.bottom()],layer.dst.aspect_ratio()));
                    overlay(p,&mut pixels,layer.dst,|x,y,_| {
                        let c = sample(bg.as_raw(),bg.width() as usize,bg.height() as usize,
                            if mirror {1.-x} else {x},y);
                        Some(if layer.shape.dim_backdrop() {c.map(|v|((v as u16*219+127)/255) as u8)} else {c})
                    });
                }
                src => {
                    let source = if src==Source::Stock {stock} else {Some(frame)};
                    let Some((sw,sh,rgb)) = source else {continue};
                    overlay(p,&mut pixels,layer.dst,|x,y,_| {
                        inside(layer.shape,layer.dst,x,y).then(||sample(rgb,*sw,*sh,
                            uv.left()+x*uv.width(),uv.top()+y*uv.height()))
                    });
                }
            }
        }
        // Берём только то, что под данной маской, включая уже размытые
        // участки именно на их позиции в стеке. Верхние слои рисует редактор.
        for step in &plan.steps[..p.op_index] {
            match step {
                Step::Image(img) => {
                    overlay(p,&mut pixels,img.dst,|x,y,base|Some(img.over(x,y,base)));
                }
                Step::Blur(i) => {
                    let prev = plan.patches[*i];
                    let data = images[*i].as_flattened();
                    overlay(p,&mut pixels,prev.dst,|x,y,_|Some(sample(data,prev.size[0],prev.size[1],x,y)));
                }
                Step::Skip => {}
            }
        }
        if p.style==PrivacyStyle::Fill{
            pixels.fill([0;3]);
            images.push(pixels);
            continue;
        }
        if p.style==PrivacyStyle::Mosaic{
            let block=(p.radius*2).max(3);
            for y in (0..h).step_by(block){for x in (0..w).step_by(block){
                let (r,b)=((x+block).min(w),(y+block).min(h));
                let mut sum=[0u32;3];
                for v in y..b{for u in x..r{for i in 0..3{sum[i]+=pixels[v*w+u][i] as u32}}}
                let color=sum.map(|s|(s/((r-x)*(b-y)) as u32) as u8);
                for v in y..b{pixels[v*w+x..v*w+r].fill(color);}
            }}
            images.push(pixels);
            continue;
        }
        let original = p.feather.map(|_|pixels.clone());
        temp.resize(w*h,[0;3]);
        for (length,stride) in [(w,1),(h,w)] {
            pass(&pixels,&mut temp,length,stride,p.radius);
            pass(&temp,&mut pixels,length,stride,p.radius);
        }
        if let (Some((core,pad)),Some(original))=(p.feather,original) {
            let step=p.dst.size()/vec2(w as f32,h as f32);
            for (i,(dst,src)) in pixels.iter_mut().zip(original).enumerate() {
                let pos=p.dst.min+vec2((i%w) as f32+0.5,(i/w) as f32+0.5)*step;
                if core.contains(pos) {continue}
                let f=(core.distance_to_pos(pos)/pad).min(1.);
                let alpha=0.5+0.5*(std::f32::consts::PI*f).cos();
                for c in 0..3 {
                    dst[c]=(src[c] as f32+(dst[c] as f32-src[c] as f32)*alpha).round() as u8;
                }
            }
        }
        images.push(pixels);
    }
    images
}

impl BlurPreview {
    pub fn invalidate(&mut self) {self.key=None;}

    pub fn paint(&mut self, pnt: &Painter, r: Rect, edit: &Edit, frame: &Frame,
                 stock: Option<&Frame>, active: &[usize]) {
        let ops: Vec<_> = active.iter().copied().map(Op::Region).collect();
        for (_, texture, dst) in self.paint_ordered(pnt, r, edit, frame, stock, &ops) {
            pnt.image(texture,dst,rect([0.,0.,1.,1.]),Color32::WHITE);
        }
    }

    /// Подготавливает только текстуры размытия. Редактор сам вставляет их
    /// между резкими слоями в указанных позициях.
    pub fn paint_ordered(&mut self, pnt: &Painter, r: Rect, edit: &Edit, frame: &Frame,
                         stock: Option<&Frame>, ops: &[Op]) -> Vec<(usize,egui::TextureId,Rect)> {
        self.paint_ordered_at(pnt,r,edit,frame,stock,ops,None)
    }

    /// Keep CPU-composited blur registered to the same animated camera crop
    /// that the result painter uses, including a paused playhead.
    pub fn paint_ordered_at(&mut self, pnt:&Painter, r:Rect, edit:&Edit, frame:&Frame,
                            stock:Option<&Frame>, ops:&[Op], source_at:Option<f64>)
        -> Vec<(usize,egui::TextureId,Rect)> {
        if ops.is_empty() || !r.is_positive() || !r.is_finite() || !valid(frame) {
            self.invalidate();
            return vec![];
        }
        let (ow,oh) = edit.out_size();
        if ow==0 || oh==0 {return vec![];}
        let scale = r.size()/vec2(ow as f32,oh as f32);
        let plan = Plan::ordered_at(edit,frame,r,ops,scale.x.min(scale.y)*pnt.ctx().pixels_per_point(),source_at);
        if self.key.as_ref()!=Some(&plan) {
            let images = composite(&plan,frame,stock.filter(|s|valid(s)));
            self.textures.truncate(plan.patches.len());
            for (i,(patch,data)) in plan.patches.iter().zip(images).enumerate() {
                let img = ColorImage::from_rgb(patch.size,data.as_flattened());
                if let Some(t) = self.textures.get_mut(i) {
                    t.set(img,TextureOptions::LINEAR);
                } else {
                    self.textures.push(pnt.ctx().load_texture("local_blur",img,TextureOptions::LINEAR));
                }
            }
        }
        let at = |v:egui::Pos2| r.min+v.to_vec2()*scale;
        let patches = plan.patches.iter().zip(&self.textures).map(|(patch,tex)| {
            (patch.op_index, tex.id(), Rect::from_min_max(at(patch.dst.min),at(patch.dst.max)))
        }).collect();
        self.key = Some(plan);
        patches
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::BlurRegion;

    #[test]
    fn timed_blur_composite_uses_animated_camera_and_static_game() {
        let mut edit=Edit::default();
        edit.mode="split".into();
        edit.size=(320,180);
        edit.a=0.;edit.b=3.;edit.dur=3.;
        edit.default_rects();
        let a=[0.05,0.10,0.37,0.62];
        let b=[0.59,0.20,0.81,0.5575];
        assert!(edit.install_camera_motion(0,vec![(0.,a),(2.,b)]));
        let frame=(320,180,vec![120;320*180*3]);
        let screen=rect([0.,0.,320.,560.]);
        let ops=[Op::Full];
        let begin=Plan::ordered_at(&edit,&frame,screen,&ops,1.,Some(0.));
        let middle=Plan::ordered_at(&edit,&frame,screen,&ops,1.,Some(1.));
        assert_eq!(begin.layers.len(),2);
        assert_eq!(middle.layers.len(),2);
        assert!((middle.layers[0].uv.left() - 0.32).abs()<1e-6);
        assert_eq!(begin.layers[1].uv,middle.layers[1].uv);
        assert_eq!(begin.layers[1].dst,middle.layers[1].dst);
        assert_eq!(edit.rects[0].rect,a);
    }


    fn blur(rect:[f64;4]) -> BlurRegion {
        BlurRegion{auto:false,review:false,feather:false,rect,strength:1.,at:0.,length:None}
    }

    fn image_op(dst: Rect, color: [u8;4], alpha: f32) -> Op {
        Op::Image{rect:dst,rgba:Arc::new(image::RgbaImage::from_pixel(1,1,image::Rgba(color))),alpha}
    }

    #[test]
    fn full_blur_includes_lower_layer_and_ignores_upper_layer() {
        let frame = (96,64,vec![0;96*64*3]);
        let edit = Edit {size:(96,64),mode:"frame".into(),..Edit::default()};
        let screen = rect([40.,22.,232.,150.]);
        let red = image_op(screen,[240,0,0,255],1.);
        let green = image_op(screen,[0,210,0,255],1.);
        let ops = [red.clone(),Op::Full,green.clone()];
        let plan = Plan::ordered(&edit,&frame,screen,&ops,1.);
        assert_eq!(plan.patches[0].op_index,1);
        assert_eq!(plan.patches[0].radius,26);
        let first = composite(&plan,&frame,None);
        assert!(first[0].iter().all(|px| *px==[240,0,0]));
        let swapped = Plan::ordered(&edit,&frame,screen,&[green,Op::Full,red],1.);
        assert!(plan!=swapped);
        assert!(composite(&swapped,&frame,None)[0].iter().all(|px| *px==[0,210,0]));
    }

    #[test]
    fn regions_preserve_intervening_overlay_and_original_op_indices() {
        let frame = (16,8,vec![0;16*8*3]);
        let edit = Edit {size:(16,8),mode:"frame".into(),
            blurs:vec![blur([0.5,0.,1.,1.])],..Edit::default()};
        let screen = rect([80.,40.,112.,56.]);
        let ops = [
            Op::Region(999),
            image_op(rect([96.,40.,98.,56.]),[255,0,0,255],1.),
            Op::Region(0),
            image_op(screen,[0,200,0,128],0.5),
            Op::Region(0),
            image_op(screen,[0,0,255,255],1.),
        ];
        let plan = Plan::ordered(&edit,&frame,screen,&ops,1.);
        assert_eq!(plan.patches.iter().map(|p|p.op_index).collect::<Vec<_>>(),[2,4]);
        let images = composite(&plan,&frame,None);
        assert_eq!(&images[0][..4],&[[142,0,0],[85,0,0],[28,0,0],[0,0,0]]);
        assert!(images[1][3][0]>0); // вторая маска размывает результат первой
        assert!(images[1].iter().all(|px|px[1]==50 && px[2]==0));
    }

    #[test]
    fn partially_offscreen_rgba_keeps_its_uv_and_transparent_edges() {
        let frame = (16,8,[0u8,100,0].repeat(16*8));
        let edit = Edit {size:(16,8),mode:"frame".into(),blurs:vec![blur([0.,0.,1.,1.])],..Edit::default()};
        let screen = rect([16.,8.,32.,16.]);
        let mut img = image::RgbaImage::from_pixel(32,8,image::Rgba([255,0,0,255]));
        for (x,_,p) in img.enumerate_pixels_mut() {
            if x>=16 {*p=image::Rgba([0,0,255,0]);}
        }
        let ops=[Op::Image{rect:rect([0.,8.,32.,16.]),rgba:Arc::new(img),alpha:1.},Op::Region(0)];
        let plan=Plan::ordered(&edit,&frame,screen,&ops,1.);
        assert!(composite(&plan,&frame,None)[0].iter().all(|px|*px==[0,100,0]));
    }

    #[test]
    fn feather_preserves_core_and_fades_only_outside() {
        let frame = (96,96,[0u8,0,0,255,255,255].repeat(96*48));
        let mut b = blur([0.25,0.25,0.75,0.75]);
        b.feather = true;
        b.strength = 100.;
        assert_eq!(b.patch(96,96),Some(([8,8,88,88],16)));
        let edit = Edit {size:(96,96),mode:"frame".into(),blurs:vec![b],..Edit::default()};
        let plan = Plan::new(&edit,&frame,&[0],1.);
        let image = composite(&plan,&frame,None);
        let sample = |x:usize|image[0][40*80+x][0];
        assert!(sample(0)<5);
        assert!((45..85).contains(&sample(8)));
        assert!((115..140).contains(&sample(16)));
        assert_eq!(sample(16),sample(40));
    }

    #[test]
    fn box_reflects_only_inside_selection_and_layers_accumulate() {
        let mut frame = (16,8,vec![0u8;16*8*3]);
        for row in frame.2.chunks_exact_mut(16*3) {
            row[..8*3].fill(255);
            row[8*3] = 255;
        }
        let b = blur([0.5,0.,1.,1.]);
        let edit = Edit {size:(16,8),mode:"frame".into(),blurs:vec![b.clone(),b],..Edit::default()};
        let plan = Plan::new(&edit,&frame,&[0,1,7],1.);
        assert_eq!(plan.patches.len(),2);
        assert_eq!(plan.patches[0].size,[8,8]);
        let images = composite(&plan,&frame,None);
        assert_eq!(&images[0][..4],&[[142,0,0],[85,0,0],[28,0,0],[0,0,0]]);
        assert!(images[1][0][0]<images[0][0][0] && images[1][3][0]>0);
        assert!(images[1].iter().all(|rgb|rgb[1..]==[0,0]));
    }

    #[test]
    fn split_camera_shape_and_stock_use_final_coordinates() {
        let mut frame = (64,32,vec![0u8;64*32*3]);
        for row in frame.2.chunks_exact_mut(64*3) {
            for (i,pixel) in row.chunks_exact_mut(3).enumerate() {pixel[(i>=32) as usize]=240;}
        }
        let stock = (16,9,[0u8,0,220].repeat(16*9));
        let mut edit = Edit {mode:"split".into(),size:(64,32),sdvg:true,sdvg_top:false,sdvg_h:480,
            stock:Some("fixture".into()), blurs:vec![blur([0.,0.,1.,1.])],..Edit::default()};
        edit.rects[0].rect=[0.,0.,0.5,1.];
        edit.rects[0].shape=FrameShape::Circle;
        edit.rects[1].rect=[0.5,0.,1.,1.];
        let plan = Plan::new(&edit,&frame,&[0],0.1);
        let [w,h]=plan.patches[0].size;
        let images=composite(&plan,&frame,Some(&stock));
        let img=&images[0];
        let at = |x:usize,y:usize|img[y*w+x];
        assert_eq!(at(w/2,h/6),[240,0,0]);
        assert!(at(1,h/6)[0]>140 && at(1,h/6)[0]<210);
        assert_eq!(at(w/2,h/2),[0,240,0]);
        assert_eq!(at(w/2,h*7/8),[0,0,220]);
    }

    #[test]
    fn local_patch_budget_and_radius_follow_output() {
        let frame=(16,9,vec![0;16*9*3]);
        let mut edit = Edit {mode:"frame".into(),size:(3840,2160),
            blurs:vec![blur([0.,0.,1.,1.]),blur([0.,1.,1.,0.])],..Edit::default()};
        let first = Plan::new(&edit,&frame,&[0,1],1.);
        assert_eq!(first.patches.len(),1);
        assert!(first.patches[0].size.iter().product::<usize>()<162_000);
        edit.blurs[0].strength=100.;
        let second = Plan::new(&edit,&frame,&[0],1.);
        assert!(second.patches[0].radius>first.patches[0].radius);
        assert!(inside(FrameShape::RoundedAt(25),rect([0.,0.,100.,100.]),0.5,0.5));
        assert!(!inside(FrameShape::RoundedAt(25),rect([0.,0.,100.,100.]),0.01,0.01));
    }
}
