use super::*;
use windows::{
    AI::MachineLearning::{
        LearningModel, LearningModelBinding, LearningModelDevice, LearningModelDeviceKind,
        LearningModelSession, TensorFloat,
    },
    core::{HSTRING, Interface, Result},
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { windows::Win32::System::WinRT::RoUninitialize() }
    }
}

pub(super) struct Engine {
    session: LearningModelSession,
    _apartment: Apartment,
}

impl Engine {
    pub(super) fn open() -> Option<Self> {
        if !crate::ff::GPU_ON.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let dir = crate::store::models_dir();
        let path = dir.join("ultraface-rfb640-8f4c6592.onnx");
        let bytes = include_bytes!("../../assets/ultraface-rfb640.onnx");
        if !path.exists() {
            use std::io::Write;
            std::fs::create_dir_all(&dir).ok()?;
            if let Ok(mut file) = std::fs::File::create_new(&path) {
                file.write_all(bytes).ok()?;
            }
        }
        if std::fs::metadata(&path).ok()?.len() != bytes.len() as u64
            || std::fs::read(&path).ok()?.as_slice() != bytes
        {
            return None;
        }
        match Self::load(&path) {
            Ok(engine) => {
                crate::diagnostics::record(format_args!("Вебка | UltraFace DirectX"));
                Some(engine)
            }
            Err(err) => {
                crate::diagnostics::record(format_args!(
                    "Вебка | DirectX недоступен {:?} — CPU",
                    err.code()
                ));
                None
            }
        }
    }

    fn load(path: &std::path::Path) -> Result<Self> {
        use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        let _apartment = Apartment;
        let model = LearningModel::LoadFromFilePath(&HSTRING::from(path.as_os_str()))?;
        let device = LearningModelDevice::Create(LearningModelDeviceKind::DirectXHighPerformance)?;
        let session = LearningModelSession::CreateFromModelOnDevice(&model, &device)?;
        Ok(Self {
            session,
            _apartment,
        })
    }

    pub(super) fn faces(&self, pixels: &[u8], w: usize, h: usize) -> Result<Vec<Face>> {
        let mut data = Vec::with_capacity(640 * 480 * 3);
        for y in 0..480 {
            let row = y * h / 480 * w;
            for x in 0..640 {
                data.push((pixels[row + x * w / 640] as f32 - 127.) / 128.);
            }
        }
        data.extend_from_within(..);
        data.extend_from_within(..640 * 480);
        let input = TensorFloat::CreateFromShapeArrayAndDataArray(&[1, 3, 480, 640], &data)?;
        let binding = LearningModelBinding::CreateFromSession(&self.session)?;
        binding.Bind(&HSTRING::from("input"), &input)?;
        let outputs = self
            .session
            .Evaluate(&binding, &HSTRING::new())?
            .Outputs()?;
        let read = |name: &str, n: usize| -> Result<Vec<f32>> {
            let tensor: TensorFloat = outputs.Lookup(&HSTRING::from(name))?.cast()?;
            let values = tensor.GetAsVectorView()?;
            let mut out = vec![0.; n];
            if values.Size()? as usize != n
                || values.GetMany(0, &mut out)? as usize != n
                || out.iter().any(|x| !x.is_finite())
            {
                return Err(windows::core::Error::from(
                    windows::Win32::Foundation::E_FAIL,
                ));
            }
            Ok(out)
        };
        let scores = read("scores", 17640 * 2)?;
        let boxes = read("boxes", 17640 * 4)?;
        let mut indices: Vec<_> = (0..17640).filter(|i| scores[2 * i + 1] >= 0.73).collect();
        indices.sort_unstable_by(|a, b| scores[2 * b + 1].total_cmp(&scores[2 * a + 1]));
        let mut result: Vec<Face> = Vec::new();
        for i in indices {
            let rect = &boxes[i * 4..i * 4 + 4];
            let x = rect[0].clamp(0., 1.) * W as f32;
            let y = rect[1].clamp(0., 1.) * H as f32;
            let w = rect[2].clamp(0., 1.) * W as f32 - x;
            let h = rect[3].clamp(0., 1.) * H as f32 - y;
            if w < 7. || h < 9. {
                continue;
            }
            if result.iter().any(|f| {
                let area = ((x + w).min(f.x + f.w) - x.max(f.x)).max(0.)
                    * ((y + h).min(f.y + f.h) - y.max(f.y)).max(0.);
                area > 0.22 * (w * h + f.w * f.h)
            }) {
                continue;
            }
            result.push(Face {
                frame: 0,
                x,
                y,
                w,
                h,
            });
            if result.len() == 32 {
                break;
            }
        }
        Ok(result)
    }
}
