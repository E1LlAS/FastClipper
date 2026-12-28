use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    for (name, size, sha) in [
        (
            "en-ru-uk.tzf",
            38_257_705,
            "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53",
        ),
        (
            "silero_vad.onnx",
            2_204_103,
            "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
        ),
        (
            "tinylid.bin",
            4_443_098,
            "3c5a84e8ef21c8245f07a9fe1f3ea2c0bf1366b2a2db7ecc26668d491ecf8e79",
        ),
    ] {
        let path = format!("vendor/tinyasr/models/{name}.gz");
        println!("cargo:rerun-if-changed={path}");
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(&bytes)),
            sha,
            "invalid model {name}"
        );
        let mut expanded = Vec::with_capacity(size);
        GzDecoder::new(&bytes[..])
            .take((size + 1) as u64)
            .read_to_end(&mut expanded)
            .unwrap();
        assert_eq!(expanded.len(), size);
        std::fs::write(dir.join(name), expanded).unwrap();
    }
}
