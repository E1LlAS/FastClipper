//! Optional local models. No third-party code or weight files are bundled.
//! Model contracts and licenses are listed in docs/editor-models.md.
use super::{Result, check};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use windows::{
    AI::MachineLearning::{
        LearningModel, LearningModelBinding, LearningModelDevice, LearningModelDeviceKind,
        LearningModelSession, TensorFloat,
    },
    core::{HSTRING, Interface},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Model {
    Person,
    Portrait,
    Voice,
    Yamnet,
    UltraFace,
    Speaker,
}
pub(crate) const ALL: &[Model] = &[Model::Speaker, Model::Person, Model::Portrait, Model::Voice];
impl Model {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Person => "YOLOX Tiny",
            Self::Portrait => "MODNet",
            Self::Voice => "MDX-Net A",
            Self::Speaker => "WeSpeaker · ResNet34",
            Self::Yamnet => "YAMNet",
            Self::UltraFace => "UltraFace",
        }
    }
    pub(crate) fn description(self) -> &'static str {
        match self {
            Self::Speaker => crate::t("Цвет субтитров по голосу · CPU"),
            Self::Person => crate::t("Поиск людей и автокадрирование · DirectX или CPU"),
            Self::Portrait => crate::t("Удаление фона вебки без хромакея · DirectX или CPU"),
            Self::Voice => crate::t("Разделение голоса и фонового звука · DirectX или CPU"),
            Self::Yamnet => crate::t("Распознавание аудиособытий · DirectX или CPU"),
            Self::UltraFace => crate::t("Поиск лиц для вебки · DirectX или CPU"),
        }
    }
    pub(crate) fn file(self) -> &'static str {
        match self {
            Self::Person => "yolox-tiny.onnx",
            Self::Portrait => "modnet.onnx",
            Self::Voice => "mdx-vocals.onnx",
            Self::Speaker => "wespeaker_en_voxceleb_resnet34_LM.onnx",
            Self::Yamnet => crate::moments::yamnet::FILE,
            Self::UltraFace => "ultraface-rfb640-8f4c6592.onnx",
        }
    }
    pub(crate) fn size(self) -> u64 {
        match self {
            Self::Person => 20_219_662,
            Self::Portrait => 25_888_640,
            Self::Voice => 29_703_204,
            Self::Speaker => 26_530_589,
            Self::Yamnet => crate::moments::yamnet::SIZE,
            Self::UltraFace => 1_588_012,
        }
    }
    fn url(self) -> Result<&'static str> {
        Ok(match self {
            Self::UltraFace => return Err(crate::t("Установи UltraFace в настройках нейросетей.").into()),
            Self::Person => {
                "https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_tiny.onnx"
            }
            Self::Portrait => {
                "https://huggingface.co/DavG25/modnet-pretrained-models/resolve/main/models/modnet_photographic_portrait_matting.onnx"
            }
            Self::Yamnet => crate::moments::yamnet::URL,
            Self::Speaker => "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/wespeaker_en_voxceleb_resnet34_LM.onnx",
            Self::Voice => {
                "https://media.githubusercontent.com/media/kuielab/mdx-net-submission/master/onnx_A/vocals.onnx"
            }
        })
    }
    pub(crate) fn digest(self) -> &'static str {
        match self {
            Self::Person => "427cc366d34e27ff7a03e2899b5e3671425c262ea2291f88bb942bc1cc70b0f7",
            Self::Portrait => "07c308cf0fc7e6e8b2065a12ed7fc07e1de8febb7dc7839d7b7f15dd66584df9",
            Self::Voice => "daba83c2ee1afee9139766ad64c9b6808d6b6f092fff04bed3338be50baac721",
            Self::Speaker => "ce2c5db3fb2c438f1d58de35577c951bc27ea0d41ef74968de4a480a1a59e39b",
            Self::Yamnet => crate::moments::yamnet::SHA256,
            Self::UltraFace => "8f4c659275977e7a3bfbfa339a9c769ad793df50f9c0baa8c14b11baa1646430",
        }
    }
    pub(crate) fn path(self) -> PathBuf {
        crate::storage::models().join(self.file())
    }
    fn valid(self, path: &Path) -> bool {
        let Ok(file) = fs::File::open(path) else {
            return false;
        };
        if !file
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() == self.size())
        {
            return false;
        }
        let mut hash = Sha256::new();
        std::io::copy(&mut file.take(self.size() + 1), &mut hash).is_ok_and(|n| n == self.size())
            && format!("{:x}", hash.finalize()) == self.digest()
    }
    pub(crate) fn verify(self) -> bool {
        self.valid(&self.path())
    }
    pub(crate) fn download(self, stop: &AtomicBool, step: &dyn Fn(String)) -> Result<PathBuf> {
        let path = self.path();
        check(stop)?;
        if self.valid(&path) {
            return Ok(path);
        }
        let url = self.url()?;
        if path.exists() {
            return Err(crate::tf!(
                "{} не прошла проверку. В «Настройки → Нейросети» нажми «Показать файл». Перемести файл в другую папку, нажми «Обновить список» и «Установить».",
                self.label()
            ));
        }
        let dir = path.parent().ok_or(crate::t("Недоступна папка моделей."))?;
        fs::create_dir_all(dir).map_err(|e| crate::store::disk_hint(&e))?;
        let temp = super::TempFile::new(dir);
        let mut file = temp.create()?;
        step(format!("Подключаюсь · {}", self.label()));
        let mut response = crate::twitch::model_agent()
            .get(url)
            .header("User-Agent", "FastClipper")
            .call()
            .map_err(|_| {
                crate::tf!(
                    "Не удалось скачать {}. Проверь подключение и повтори.",
                    self.label()
                )
            })?;
        if !response.status().is_success() {
            return Err(format!(
                "{} · HTTP {}",
                self.label(),
                response.status().as_u16()
            ));
        }
        let mut stream = response.body_mut().as_reader().take(self.size() + 1);
        let mut buf = vec![0; 128 * 1024];
        let mut bytes = 0;
        let mut sha = Sha256::new();
        loop {
            check(stop)?;
            let n = stream
                .read(&mut buf)
                .map_err(|_| crate::t("Загрузка модели прервана. Повтори попытку."))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])
                .map_err(|e| crate::store::disk_hint(&e))?;
            sha.update(&buf[..n]);
            bytes += n as u64;
            step(crate::transfer::file_progress(self.label(), bytes, self.size()));
        }
        check(stop)?;
        if bytes != self.size() || format!("{:x}", sha.finalize()) != self.digest() {
            return Err(crate::tf!(
                "{} не прошла проверку SHA-256. Повтори загрузку.",
                self.label()
            ));
        }
        file.sync_all().map_err(|e| crate::store::disk_hint(&e))?;
        drop(file);
        // Never replace a different file created during the download.
        crate::store::publish_created(&temp.0,&path).map_err(|e|crate::store::disk_hint(&e))?;
        Ok(path)
    }
}

pub(super) struct Apartment;
impl Apartment {
    pub(super) fn open() -> Result<Self> {
        use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
            .map_err(|_| crate::t("Не удалось запустить Windows Runtime."))?;
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { windows::Win32::System::WinRT::RoUninitialize() }
    }
}

mod device;
pub(crate) use device::selected as selected_device;
mod worker;
pub(crate) use worker::{Network, run_worker};

// This implementation is only constructed in an isolated child. Windows ML
// can unload factories on the last RoUninitialize and native providers can
// abort on a driver error, neither should bring down an open project.
struct Native {
    session: LearningModelSession,
    _model: LearningModel,
    kind: Model,
    _apartment: Apartment,
}
impl Native {
    fn load(kind: Model, path: &Path, device: u32) -> Result<Self> {
        let apartment = Apartment::open()?;
        let model =
            LearningModel::LoadFromFilePath(&HSTRING::from(path.as_os_str())).map_err(|e| {
                crate::tf!(
                    "Windows ML не открыла {} ({:?}). Проверь обновления Windows.",
                    kind.label(),
                    e.code()
                )
            })?;
        let device = match device {
            worker::CPU => LearningModelDevice::Create(LearningModelDeviceKind::Cpu),
            worker::AUTO => {
                LearningModelDevice::Create(LearningModelDeviceKind::DirectXHighPerformance)
            }
            index => device::selected(index),
        }
        .map_err(|_| crate::t("Не удалось инициализировать устройство Windows ML."))?;
        let session =
            LearningModelSession::CreateFromModelOnDevice(&model, &device).map_err(|e| {
                crate::tf!(
                    "Не удалось запустить {} ({:?}). Проверь запас памяти.",
                    kind.label(),
                    e.code()
                )
            })?;
        Ok(Self {
            session,
            _model: model,
            kind,
            _apartment: apartment,
        })
    }
    fn predict(&self, data: &[f32], shape: [i64; 4], expected: usize) -> Result<Vec<f32>> {
        let eval = || -> windows::core::Result<Vec<f32>> {
            let (input_name, output_name, dims) = match self.kind {
                Model::Person => ("images", "output", &shape[..]),
                Model::Yamnet => ("patches", "scores", &shape[1..]),
                Model::Speaker => ("feats", "embs", &shape[1..]),
                Model::UltraFace => ("input", "scores", &shape[..]),
                _ => ("input", "output", &shape[..]),
            };
            let input = TensorFloat::CreateFromShapeArrayAndDataArray(dims, data)?;
            let binding = LearningModelBinding::CreateFromSession(&self.session)?;
            binding.Bind(&HSTRING::from(input_name), &input)?;
            let result = self.session.Evaluate(&binding, &HSTRING::new())?;
            let outputs = result.Outputs()?;
            let read = |name: &str, dst: &mut [f32]| -> windows::core::Result<bool> {
                let output: TensorFloat = outputs.Lookup(&HSTRING::from(name))?.cast()?;
                let values = output.GetAsVectorView()?;
                Ok(values.Size()? as usize == dst.len()
                    && values.GetMany(0, dst)? as usize == dst.len())
            };
            let mut out = vec![0.; expected];
            if self.kind == Model::UltraFace {
                let (scores, boxes) = out.split_at_mut(17640 * 2);
                if !read(output_name, scores)? || !read("boxes", boxes)? {
                    return Ok(Vec::new());
                }
            } else if !read(output_name, &mut out)? {
                return Ok(Vec::new());
            }
            Ok(out)
        };
        let result = eval().map_err(|e| {
            crate::tf!(
                "{} · Windows ML не обработала данные ({:?}).",
                self.kind.label(),
                e.code()
            )
        })?;
        if result.len() != expected
            || !result
                .iter()
                .all(|v| v.is_finite() && (self.kind != Model::Yamnet || (0.0..=1.0).contains(v)))
        {
            return Err(crate::tf!(
                "Некорректный результат модели {}.",
                self.kind.label()
            ));
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires local editor QA models and Windows ML"]
    fn pinned_models_load_and_predict() {
        for &(model, shape, out) in &[
            (Model::Person, [1, 3, 416, 416], 3549 * 85),
            (Model::UltraFace, [1, 3, 480, 640], 17640 * 6),
            (Model::Portrait, [1, 3, 256, 320], 256 * 320),
            (Model::Voice, [1, 4, 2048, 512], 4 * 2048 * 512),
        ] {
            let root =
                PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated QA profile"));
            let path = root.join("models").join(model.file());
            assert!(model.valid(&path));
            let x: Vec<f32> = (0..shape.iter().product::<i64>())
                .map(|i| (i % 87) as f32 / 87.)
                .collect();
            for gpu in [false, true] {
                let mut network = Network::load(model, &path, gpu);
                let result = network
                    .predict(&x, shape, out, &AtomicBool::new(false))
                    .unwrap();
                eprintln!("{model:?} {} · {} values", network.device(), result.len());
                assert!(result.iter().any(|v| v.abs() > 1e-6));
            }
        }
    }
}
