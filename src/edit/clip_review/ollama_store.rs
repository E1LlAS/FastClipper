//! Read a single known bge-m3 manifest plus its bounded metadata. Local
//! evidence hides repetitive setup links; only the live Ollama catalog
//! enables search. No downloads, model execution or recursive discovery.
use std::{fs, io::{self, Read}, path::{Path, PathBuf}};

const NAMES: [&str; 3] = [
    "manifests-v2/ollama.com/library/bge-m3/latest",
    "manifests/registry.ollama.ai/library/bge-m3/latest",
    "manifests/ollama.com/library/bge-m3/latest",
];
const MANIFEST_LIMIT: u64 = 128 * 1024;

#[derive(serde::Deserialize)]
struct Descriptor {
    #[serde(rename = "mediaType")]
    kind: String,
    digest: String,
    size: u64,
}

#[derive(serde::Deserialize)]
struct Manifest {
    #[serde(rename = "schemaVersion")]
    version: u8,
    config: Descriptor,
    layers: Vec<Descriptor>,
}

fn local_absolute(p: &Path) -> bool {
    if !p.is_absolute() { return false; }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        matches!(p.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    }
    #[cfg(not(windows))]
    true
}

fn beneath(root: &Path, path: &Path) -> io::Result<PathBuf> {
    let own = path.canonicalize()?;
    if own.starts_with(root) && local_absolute(&own) && fs::metadata(&own)?.is_file() {
        Ok(own)
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidData, "outside the local Ollama store"))
    }
}

fn model_root() -> Option<PathBuf> {
    // Match Ollama's override semantics; do not search all users, drives or
    // older FastClipper profiles to guess another installation.
    let p = if let Some(value) = std::env::var_os("OLLAMA_MODELS").filter(|p| !p.is_empty()) {
        PathBuf::from(value)
    } else {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
        PathBuf::from(home).join(".ollama").join("models")
    };
    local_absolute(&p).then_some(p)
}

fn blob(root: &Path, item: &Descriptor) -> Option<PathBuf> {
    let digest = item.digest.strip_prefix("sha256:").or_else(|| item.digest.strip_prefix("sha256-"))?;
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) || item.size == 0 { return None; }
    let path = beneath(root, &root.join("blobs").join(format!("sha256-{}", digest.to_ascii_lowercase()))).ok()?;
    (fs::metadata(&path).ok()?.len() == item.size).then_some(path)
}

fn installed_under(base: &Path) -> Option<bool> {
    let root = base.canonicalize().ok()?;
    if !local_absolute(&root) { return None; }
    // A higher-priority valid manifest may describe a partially installed
    // new model; don't fall back to a possibly obsolete alias.
    let path = NAMES.iter().map(|name| root.join(name)).find(|p| fs::symlink_metadata(p).is_ok())?;
    let file = fs::File::open(beneath(&root, &path).ok()?).ok()?;
    let mut body = Vec::new();
    file.take(MANIFEST_LIMIT + 1).read_to_end(&mut body).ok()?;
    if body.len() as u64 > MANIFEST_LIMIT { return None; }
    let m: Manifest = serde_json::from_slice(&body).ok()?;
    if m.version != 2 || m.layers.is_empty() || m.layers.len() > 32 { return None; }
    blob(&root, &m.config)?;
    let mut weights = false;
    for layer in &m.layers {
        let file = blob(&root, layer)?;
        if layer.kind == "application/vnd.ollama.image.model" {
            let mut magic = [0; 4];
            fs::File::open(file).ok()?.read_exact(&mut magic).ok()?;
            if &magic != b"GGUF" { return None; }
            weights = true;
        }
    }
    // Exact catalog identity, matching declared size and the model header
    // are evidence of installation, not an assurance of full model integrity.
    Some(weights)
}

pub(super) fn bge_installed() -> bool {
    model_root().and_then(|root| installed_under(&root)) == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{create_dir_all, write};

    fn fixture() -> (std::sync::Arc<crate::live::SessionDir>, PathBuf, PathBuf) {
        let dir = crate::live::SessionDir::new("bge-catalog-test").unwrap();
        let manifest = dir.0.join(NAMES[1]);
        let blobs = dir.0.join("blobs");
        create_dir_all(manifest.parent().unwrap()).unwrap();
        create_dir_all(&blobs).unwrap();
        let config = "a".repeat(64);
        let weights = "b".repeat(64);
        write(blobs.join(format!("sha256-{config}")), b"json").unwrap();
        let model = blobs.join(format!("sha256-{weights}"));
        write(&model, b"GGUFtest").unwrap();
        write(&manifest, serde_json::json!({
            "schemaVersion": 2,
            "config": {"mediaType": "application/vnd.docker.container.image.v1+json",
                         "digest": format!("sha256:{config}"), "size": 4},
            "layers": [{"mediaType":"application/vnd.ollama.image.model",
                        "digest": format!("sha256:{weights}"), "size": 8}]
        }).to_string()).unwrap();
        (dir, manifest, model)
    }

    #[test]
    fn manifest_confirms_exact_bge_installation_without_service() {
        let (dir, manifest, model) = fixture();
        assert_eq!(installed_under(&dir.0), Some(true));
        write(&model, b"BAD!test").unwrap();
        assert_ne!(installed_under(&dir.0), Some(true));
        write(&model, b"GGUF").unwrap();
        assert_ne!(installed_under(&dir.0), Some(true));
        write(&model, b"GGUFtest").unwrap();
        let v2 = dir.0.join(NAMES[0]);
        create_dir_all(v2.parent().unwrap()).unwrap();
        fs::rename(&manifest, &v2).unwrap();
        assert_eq!(installed_under(&dir.0), Some(true));
        fs::rename(v2, dir.0.join("wrong-model")).unwrap();
        assert_ne!(installed_under(&dir.0), Some(true));
    }

    #[test]
    fn catalog_blob_names_cannot_escape_the_configured_root() {
        let (dir, manifest, _) = fixture();
        let mut data: serde_json::Value = serde_json::from_str(&fs::read_to_string(&manifest).unwrap()).unwrap();
        data["layers"][0]["digest"] = serde_json::json!("sha256:../../somewhere");
        write(&manifest, data.to_string()).unwrap();
        assert_ne!(installed_under(&dir.0), Some(true));
    }
}
