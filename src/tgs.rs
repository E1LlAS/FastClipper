//! Telegram хранит .tgs как Lottie в gzip. Рендер идёт в рабочем потоке импорта.
//! У ThorVG выключены выражения, изображения, системные шрифты и внутренние потоки.
use flate2::read::GzDecoder;
use sk_thorvg_sys as tvg;
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::sync::Mutex;

static RENDER: Mutex<()> = Mutex::new(());
const SIDE: u32 = 512;
const LIMIT: u64 = 4 * 1024 * 1024;

struct Animation {
    json: Vec<u8>,
    frames: u32,
}

fn unpack(bytes: &[u8]) -> Result<Animation, String> {
    if bytes.len() > 256 * 1024 { return Err(crate::t("Размер TGS превышает 256 КБ.").into()); }
    let mut json = Vec::new();
    GzDecoder::new(bytes).take(LIMIT+1).read_to_end(&mut json)
        .map_err(|_| crate::t("Не удалось распаковать стикер TGS."))?;
    if json.len() as u64 > LIMIT { return Err(crate::t("Слишком сложная анимация TGS.").into()); }
    let obj: serde_json::Value = serde_json::from_slice(&json).map_err(|_| crate::t("Повреждён файл TGS."))?;
    let n = |k:&str| obj[k].as_f64().unwrap_or_default();
    let (w,h,fps,len) = (n("w"),n("h"),n("fr"),n("op")-n("ip"));
    if !(1.0..=1024.0).contains(&w) || w!=h || !(1.0..=120.0).contains(&fps)
        || !(1.0..=480.0).contains(&len) || len/fps>4.0
        || !obj["layers"].as_array().is_some_and(|a| !a.is_empty() && a.len()<=1024) {
        return Err(crate::t("Нужен квадратный стикер TGS длительностью до 4 секунд.").into());
    }
    if let Some(assets) = obj["assets"].as_array()
        && (assets.len()>1024 || assets.iter().any(|a| a.get("p").is_some() || a.get("u").is_some())) {
            return Err(crate::t("Внешние изображения в TGS не поддерживаются.").into());
        }
    if obj["fonts"].is_object() || json.contains(&0) { return Err(crate::t("В TGS нужны только векторные слои.").into()); }
    // Передаём тот же набор проверенных полей без дубликатов ключей.
    let json = serde_json::to_vec(&obj).map_err(|_| crate::t("Повреждённый стикер."))?;
    Ok(Animation {json,frames: (30.0*len/fps).round().max(1.0) as u32})
}

struct Scene {
    canvas: tvg::Tvg_Canvas,
    anim: tvg::Tvg_Animation,
}
impl Drop for Scene {
    fn drop(&mut self) {
        // SAFETY: Scene создаётся после инициализации движка и не переживает блокировку RENDER.
        unsafe {
            if !self.canvas.is_null() { tvg::tvg_canvas_destroy(self.canvas); }
            if !self.anim.is_null() { tvg::tvg_animation_del(self.anim); }
            tvg::tvg_engine_term();
        }
    }
}

fn check(result:tvg::Tvg_Result) -> Result<(),String> {
    result.ok().map_err(|code|crate::tf!("Не удалось отрисовать стикер TGS ({}).",code.name()))
}

pub fn render(bytes:&[u8], target:&Path) -> Result<(),String> {
    let source = unpack(bytes)?;
    let _guard = RENDER.lock().unwrap_or_else(|e|e.into_inner());
    let mut pixels = vec![0u32;(SIDE*SIDE) as usize];
    let mut out = BufWriter::new(std::fs::File::create(target).map_err(|e|e.to_string())?);
    let mut visible = false;
    // SAFETY: Tvg_Canvas работает синхронно. Выделенный буфер живёт дольше сцены,
    // размеры и шаг совпадают. Доступ к байтам только после canvas_sync.
    unsafe {
        check(tvg::tvg_engine_init(0))?;
        let scene = Scene {
            canvas: tvg::tvg_swcanvas_create(tvg::Tvg_Engine_Option::TVG_ENGINE_OPTION_NONE),
            anim: tvg::tvg_animation_new(),
        };
        if scene.canvas.is_null() || scene.anim.is_null() { return Err(crate::t("Не удалось открыть стикер.").into()); }
        let picture = tvg::tvg_animation_get_picture(scene.anim);
        if picture.is_null() { return Err(crate::t("Стикер не содержит изображения.").into()); }
        check(tvg::tvg_swcanvas_set_target(scene.canvas,pixels.as_mut_ptr(),SIDE,SIDE,SIDE,
            tvg::Tvg_Colorspace::TVG_COLORSPACE_ABGR8888S))?;
        check(tvg::tvg_picture_load_data(picture, source.json.as_ptr().cast(),source.json.len() as u32,
            c"lottie".as_ptr(), std::ptr::null(),true))?;
        check(tvg::tvg_picture_set_size(picture,SIDE as f32,SIDE as f32))?;
        let mut count=0.0;
        check(tvg::tvg_animation_get_total_frame(scene.anim,&mut count))?;
        if !(1.0..=481.0).contains(&count) {return Err(crate::t("Нет кадров в TGS.").into());}
        check(tvg::tvg_canvas_add(scene.canvas,picture))?;
        for i in 0..source.frames {
            if i>0 && count>1.0 {
                check(tvg::tvg_animation_set_frame(scene.anim,i as f32*count/source.frames as f32))?;
                check(tvg::tvg_canvas_update(scene.canvas))?;
            }
            check(tvg::tvg_canvas_draw(scene.canvas,true))?;
            check(tvg::tvg_canvas_sync(scene.canvas))?;
            let frame = std::slice::from_raw_parts(pixels.as_ptr().cast::<u8>(),pixels.len()*4);
            visible |= pixels.iter().any(|c| *c >> 24 != 0);
            out.write_all(frame).map_err(|e| crate::tf!("Не удалось подготовить TGS. {e}"))?;
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    if !visible { return Err(crate::t("В стикере нет видимых кадров.").into()); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pack(json:&str)->Vec<u8> {
        let mut enc=flate2::write::GzEncoder::new(Vec::new(),flate2::Compression::fast());
        enc.write_all(json.as_bytes()).unwrap();
        enc.finish().unwrap()
    }
    #[test]
    fn rejects_broken_assets_and_large_data() {
        assert!(unpack(b"garbage").is_err());
        assert!(unpack(&pack(&" ".repeat(LIMIT as usize+1))).is_err());
        assert!(unpack(&pack(r#"{"fr":60,"ip":0,"op":60,"w":512,"h":512,"layers":[{}],"assets":[{"p":"external"}]}"#)).is_err());
    }
    #[test]
    fn draws_transparent_colored_shape() {
        let data=pack(r#"{"v":"5.7.4","fr":30,"ip":0,"op":3,"w":512,"h":512,"layers":[{"ty":4,"ind":1,"sr":1,"ks":{"o":{"k":100},"r":{"k":0},"p":{"k":[256,256]},"a":{"k":[0,0]},"s":{"k":[100,100]}},"ip":0,"op":3,"st":0,"shapes":[{"ty":"el","s":{"k":[160,160]},"p":{"k":[0,0]}},{"ty":"fl","c":{"k":[1,0,0,1]},"o":{"k":100}}]}]}"#);
        let path=std::env::temp_dir().join(format!("fc_tgs_{:x}.rgba",rand::random::<u64>()));
        render(&data,&path).unwrap();
        let pixels=std::fs::read(&path).unwrap();
        let _=std::fs::remove_file(path);
        assert_eq!(pixels.len(),3*512*512*4);
        assert_eq!(pixels[3],0);
        let mid=(256*512+256)*4;
        assert_eq!(&pixels[mid..mid+4],&[255,0,0,255]);
    }
}
