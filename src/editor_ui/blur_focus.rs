//! Strict blur: one extra pass on the most magnified visible edit region.
//! The whole-source pass still runs for every distinct sampled frame.
use crate::edit::{Edit, Rect4, Src};
use image::RgbImage;

pub(super) fn focus(e: &Edit, time: f64) -> Option<Rect4> {
    let (w,h) = e.out_size();
    let output = (w as f64 * h as f64).max(1.0);
    e.regions_at(w as f32,h as f32,time).into_iter().filter_map(|(dst,src)| {
        let Src::Frame(uv) = src else { return None; };
        let r = uv.map(|v| (v as f64).clamp(0.0,1.0));
        let (rw,rh)=(r[2]-r[0],r[3]-r[1]);
        let portion = rw * rh;
        let visible = ((dst[2]-dst[0]) as f64 * (dst[3]-dst[1]) as f64) / output;
        // Don't rescan the entire input, upsample tiny noise, or focus barely visible overlays.
        if !(0.025..=0.68).contains(&portion) || visible < 0.12 { return None; }
        Some((r, visible / portion.sqrt()))
    }).max_by(|a,b| a.1.total_cmp(&b.1)).map(|(r,_)|r)
}

pub(super) fn crop(rgb: &[u8], size: (u32,u32), r: Rect4) -> Option<(Vec<u8>,(u32,u32),Rect4)> {
    let scale = 640.0 / size.0.max(size.1).max(1) as f64;
    let (w,h)=((size.0 as f64*scale).floor(),(size.1 as f64*scale).floor());
    let left=(r[0]*w).floor().clamp(0.0,w) as u32;
    let top=(r[1]*h).floor().clamp(0.0,h) as u32;
    let right=(r[2]*w).ceil().clamp(0.0,w) as u32;
    let bottom=(r[3]*h).ceil().clamp(0.0,h) as u32;
    let (cw,ch)=(right.saturating_sub(left),bottom.saturating_sub(top));
    if cw.min(ch) < 38 { return None; }
    let source = image::ImageBuffer::<image::Rgb<u8>, &[u8]>::from_raw(640,640,rgb)?;
    let cut = image::imageops::crop_imm(&source,left,top,cw,ch);
    let resize=640.0/cw.max(ch) as f64;
    let tile=image::imageops::resize(&*cut,(cw as f64 * resize).round() as u32,
        (ch as f64 * resize).round() as u32,image::imageops::FilterType::Triangle);
    let mut input=RgbImage::new(640,640);
    image::imageops::replace(&mut input,&tile,0,0);
    Some((input.into_raw(),(cw,ch),[left as f64/w,top as f64/h,right as f64/w,bottom as f64/h]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrow_source_region_is_magnified_and_mapped_to_same_window() {
        let e=Edit {size:(1920,1080), fill_x:0.21, ..Edit::default()};
        let r=focus(&e,0.).unwrap();
        assert!(r[2]<0.41 && r[0]>0.);
        let source = RgbImage::from_fn(640,640,|x,y| {
            if x<270 && y<360 {image::Rgb([7,82,190])} else {image::Rgb([220,7,0])}
        });
        let (bytes,(w,h),actual) = crop(source.as_raw(),e.size,r).unwrap();
        assert!(w < h);
        assert!(actual[0]<=r[0] && actual[2]>=r[2]);
        assert_eq!(&bytes[..3], &[7,82,190]);
        assert_eq!(&bytes[(640-1)*3..640*3], &[0,0,0]);
        let e2=Edit {fill_x:0.79,..e.clone()};
        assert_ne!(focus(&e,0.),focus(&e2,0.));
        assert_ne!(super::super::analysis_scope::visual_layout_key(&e),super::super::analysis_scope::visual_layout_key(&e2));
    }
    #[test]
    fn no_extra_pass_for_entire_source_or_unreadably_tiny_crop() {
        let e=Edit {size:(1080,1920),..Edit::default()};
        assert!(focus(&e,0.).is_none());
        assert!(crop(&vec![0;640*640*3],e.size,[0.,0.,0.02,0.02]).is_none());
    }
}
