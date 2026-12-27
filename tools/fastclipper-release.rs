//! Offline only. No uploading, publishing, or private-key material in stdout.
#[path = "../src/update/manifest.rs"]
mod manifest;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use manifest::{Envelope, Payload};
use ring::signature::{Ed25519KeyPair, KeyPair};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const VERSION: &str = env!("FASTCLIPPER_VERSION");
type Result<T> = std::result::Result<T, &'static str>;

fn create_new(path: &Path, data: &[u8]) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|_| "Не удалось создать файл. Укажи свободное имя в доступной папке.")?;
    file.write_all(data)
        .and_then(|_| file.sync_all())
        .map_err(|_| "Не удалось записать файл целиком.")
}
fn key_path(path: &Path) -> Result<PathBuf> {
    let repo = std::fs::canonicalize(env!("CARGO_MANIFEST_DIR"))
        .map_err(|_| "Нет доступа к папке исходников.")?;
    let dir = std::fs::canonicalize(path.parent().ok_or("Укажи папку для ключа.")?)
        .map_err(|_| "Папка ключа недоступна.")?;
    if !path.is_absolute()
        || path.extension().is_none_or(|v| v != "pk8")
        || dir.starts_with(repo)
        || dir.ancestors().any(|d| d.join(".git").exists())
        || path.file_name().unwrap().to_string_lossy().contains(':')
    {
        return Err("Для ключа укажи абсолютный путь к файлу .pk8 в личной папке вне репозитория.");
    }
    Ok(dir.join(path.file_name().unwrap()))
}
fn read_key(path: &Path) -> Result<Ed25519KeyPair> {
    let path = key_path(path)?;
    let bytes = read_small(&path, 1024).map_err(|_| "Проверь файл ключа.")?;
    Ed25519KeyPair::from_pkcs8(&bytes).map_err(|_| "Неверный формат ключа Ed25519.")
}
fn init(path: &Path) -> Result<()> {
    let path = key_path(path)?;
    if path.try_exists().unwrap_or(true) || path.with_extension("pub").try_exists().unwrap_or(true)
    {
        return Err("Указанный файл ключа или .pub уже существует. Замена запрещена.");
    }
    let bytes = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
        .map_err(|_| "Не удалось создать ключ.")?;
    create_new(&path, bytes.as_ref())?;
    write_public(&path)
}
fn write_public(path: &Path) -> Result<()> {
    let key = read_key(path)?;
    create_new(
        &path.with_extension("pub"),
        STANDARD.encode(key.public_key().as_ref()).as_bytes(),
    )
}
fn read_small(path: &Path, limit: u64) -> Result<Vec<u8>> {
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= limit)
    {
        return Err("Нужен обычный файл допустимого размера.");
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|_| "Не удалось прочитать файл.")?;
    if bytes.len() as u64 > limit {
        return Err("Размер файла изменился.");
    }
    Ok(bytes)
}

fn read_public(path: &Path) -> Result<[u8; 32]> {
    if path.extension().is_none_or(|v| v != "pub") {
        return Err("Для проверки нужен открытый ключ .pub.");
    }
    let bytes = read_small(path, 128)?;
    std::str::from_utf8(&bytes)
        .ok()
        .and_then(|v| manifest::public(v.trim()))
        .ok_or("Неверный открытый ключ.")
}

fn image(exe: &Path, build: u64, public: &[u8; 32]) -> Result<Payload> {
    if exe.file_name().is_none_or(|s| s != manifest::FILE)
        || !exe.symlink_metadata().is_ok_and(|m| {
            m.is_file() && (manifest::MIN_EXE..=manifest::MAX_EXE).contains(&m.len())
        })
    {
        return Err("Нужен файл FastClipper.exe для Windows x64.");
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    // Keep the Windows image stable across stamp inspection and hashing.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1); // FILE_SHARE_READ
    }
    let file = options
        .open(exe)
        .map_err(|_| "Не удалось открыть приложение.")?;
    let size = file
        .metadata()
        .map_err(|_| "Не удалось определить размер приложения.")?
        .len();
    if !manifest::matches_image(exe, VERSION, build, public) {
        return Err(
            "Версия, номер сборки или доверенный ключ в приложении не совпадают с параметрами подписи.",
        );
    }
    let mut hash = Sha256::new();
    let count = std::io::copy(&mut file.take(size + 1), &mut hash)
        .map_err(|_| "Ошибка чтения приложения.")?;
    if count != size {
        return Err("Размер файла изменился.");
    }
    Ok(Payload {
        schema: manifest::SCHEMA.into(),
        repository: manifest::REPOSITORY.into(),
        version: VERSION.into(),
        build,
        platform: manifest::PLATFORM.into(),
        asset: manifest::FILE.into(),
        size,
        sha256: format!("{:x}", hash.finalize()),
    })
}

fn verify(public: &[u8; 32], exe: &Path) -> Result<Payload> {
    let raw = read_small(&exe.with_file_name(manifest::NAME), manifest::LIMIT)?;
    let payload = Envelope::read(&raw, public)
        .ok_or("Не удалось проверить подпись манифеста.")?
        .release;
    if payload != image(exe, payload.build, public)? {
        return Err("Приложение не соответствует подписанному манифесту.");
    }
    Ok(payload)
}

fn sign(path: &Path, build: u64, exe: &Path, previous: Option<&Path>) -> Result<()> {
    let secret = key_path(path)?;
    let output = exe
        .canonicalize()
        .map_err(|_| "Не удалось найти приложение.")?;
    if output.parent() == secret.parent() {
        return Err("Храни ключ отдельно от папки выпуска.");
    }
    let key = read_key(path)?;
    let public =
        manifest::public(&STANDARD.encode(key.public_key().as_ref())).ok_or("Неверный ключ.")?;
    if let Some(previous) = previous {
        let prior = verify(&public, previous)?;
        if build <= prior.build {
            return Err(
                "Номер исправления должен быть больше номера предыдущей подписанной сборки.",
            );
        }
    }
    let release = image(exe, build, &public)?;
    let msg = release.bytes().ok_or("Не удалось собрать манифест.")?;
    let data = Envelope {
        release,
        signature: STANDARD.encode(key.sign(&msg).as_ref()),
    };
    let encoded = serde_json::to_vec_pretty(&data).map_err(|_| "Не удалось записать манифест.")?;
    if Envelope::read(&encoded, &public).is_none() {
        return Err("Контрольная проверка не пройдена.");
    }
    create_new(&exe.with_file_name(manifest::NAME), &encoded)
}
fn run() -> Result<&'static str> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [cmd, path] if cmd == "init" => {
            init(Path::new(path))?;
            Ok("Ключ и файл .pub созданы. Храни .pk8 отдельно от исходников и выпусков.")
        }
        [cmd, path] if cmd == "public" => {
            write_public(Path::new(path))?;
            Ok("Создан файл .pub.")
        }
        [cmd, path, exe] if cmd == "verify" => {
            let public = read_public(Path::new(path))?;
            let p = verify(&public, Path::new(exe))?;
            println!(
                "FastClipper {} · сборка {} · SHA-256 {}",
                p.version, p.build, p.sha256
            );
            Ok("Подпись и файл проверены.")
        }
        [cmd, path, number, exe, prior @ ..]
            if (cmd == "sign" && prior.is_empty()) || (cmd == "patch" && prior.len() == 1) =>
        {
            let n = number
                .to_str()
                .and_then(manifest::number)
                .ok_or("Нужен целый положительный номер сборки.")?;
            sign(
                Path::new(path),
                n,
                Path::new(exe),
                prior.first().map(Path::new),
            )?;
            Ok("Подписанный манифест сохранён рядом с FastClipper.exe.")
        }
        _ => Err(
            "fc-release init <key.pk8> | public <key.pk8> | sign <key.pk8> <build> <FastClipper.exe> | patch <key.pk8> <build> <FastClipper.exe> <previous/FastClipper.exe> | verify <key.pub> <FastClipper.exe>",
        ),
    }
}
fn main() {
    match run() {
        Ok(msg) => println!("{msg}"),
        Err(msg) => {
            eprintln!("{msg}");
            std::process::exit(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct DisposableKey(PathBuf);

    impl Drop for DisposableKey {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn offline_release_tool_only_signs_matching_binaries() {
        let dir =
            std::env::temp_dir().join(format!("fc-release-test-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let secret = dir.join("ephemeral.pk8");
        let cleanup = DisposableKey(secret.clone());
        let pubfile = secret.with_extension("pub");
        let first = dir.join("first");
        std::fs::create_dir(&first).unwrap();
        let exe = first.join(manifest::FILE);
        let json = first.join(manifest::NAME);
        assert!(key_path(&Path::new(env!("CARGO_MANIFEST_DIR")).join("never-write.pk8")).is_err());
        init(&secret).unwrap();
        assert!(init(&secret).is_err());
        let public = std::fs::read_to_string(&pubfile).unwrap();
        let key = manifest::public(&public).unwrap();
        // Non-runnable synthetic bytes, deliberately split across a read boundary.
        let mut bytes = vec![0u8; 1_000_001];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60] = 128;
        bytes[128..134].copy_from_slice(b"PE\0\0\x64\x86");
        let stamp = manifest::stamp(VERSION, "18", &public);
        let offset = 65536 + stamp.len() - 6;
        bytes[offset..offset + stamp.len()].copy_from_slice(&stamp);
        std::fs::write(&exe, &bytes).unwrap();
        assert!(sign(&secret, 19, &exe, None).is_err());
        assert!(!json.exists());
        sign(&secret, 18, &exe, None).unwrap();
        assert!(sign(&secret, 18, &exe, None).is_err());
        assert_eq!(
            verify(&read_public(&pubfile).unwrap(), &exe).unwrap().build,
            18
        );
        assert!(verify(&[0; 32], &exe).is_err());
        let encoded = std::fs::read(&json).unwrap();
        let parsed = Envelope::read(&encoded, &key).unwrap();
        assert_eq!(parsed.release.build, 18);
        assert_eq!(parsed.release.version, VERSION);
        assert_eq!(
            parsed.release.sha256,
            format!("{:x}", Sha256::digest(&bytes))
        );
        assert!(!manifest::matches_image(&exe, "0.0.0", 18, &key));
        let mut changed = parsed.clone();
        changed.release.build += 1;
        assert!(!changed.authentic(&key));
        assert!(Envelope::read(&encoded, &[0; 32]).is_none());
        let next_dir = dir.join("next");
        std::fs::create_dir(&next_dir).unwrap();
        let next = next_dir.join(manifest::FILE);
        let proof = next_dir.join(manifest::NAME);
        std::fs::write(&next, &bytes).unwrap();
        assert!(sign(&secret, 18, &next, Some(&exe)).is_err());
        assert!(!proof.exists());
        let stamp = manifest::stamp(VERSION, "19", &public);
        bytes[offset..offset + stamp.len()].copy_from_slice(&stamp);
        let earlier = manifest::stamp(VERSION, "18", &public);
        bytes[512..512 + earlier.len()].copy_from_slice(&earlier);
        std::fs::write(&next, &bytes).unwrap();
        assert!(sign(&secret, 19, &next, Some(&exe)).is_err());
        assert!(!proof.exists());
        bytes[512..512 + earlier.len()].fill(0);
        std::fs::write(&next, &bytes).unwrap();
        sign(&secret, 19, &next, Some(&exe)).unwrap();
        assert_eq!(verify(&key, &next).unwrap().build, 19);
        bytes[999_999] ^= 1;
        std::fs::write(&next, &bytes).unwrap();
        assert!(verify(&key, &next).is_err());
        std::fs::remove_file(proof).unwrap();
        std::fs::remove_file(next).unwrap();
        std::fs::remove_dir(next_dir).unwrap();
        drop(cleanup);
        assert!(!secret.exists());
        assert!(verify(&read_public(&pubfile).unwrap(), &exe).is_ok());
        for path in [pubfile, exe, json] {
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(first).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
