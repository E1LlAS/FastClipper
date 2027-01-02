//! Twitch access is granted by a bearer token. Only a versioned Windows
//! current-user DPAPI envelope is allowed in a new config or profile copy.
use super::{Map, Path, Value, io};
use serde::{Deserialize, Serialize};

const KEY: &str = "twitch_credential";
const VERSION: &str = "windows-dpapi-user-v1";
const FIELDS: [&str; 5] = ["token", "token_login", "token_client", "token_refresh", "token_user_id"];
const MAX_BLOB: usize = 64 * 1024;

pub(super) fn reserved(key: &str) -> bool { key == KEY || FIELDS.contains(&key) }

pub(super) fn safe_rest<S: serde::Serializer>(rest: &Map<String, Value>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_map(rest.iter().filter(|(key, _)| !reserved(key)))
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Login {
    pub token: String,
    pub login: String,
    pub client: String,
    // Keep an access-only login readable by the previous strict v1 decoder.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub refresh: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user_id: String,
}

impl From<crate::twitch::TokenInfo> for Login {
    fn from(info: crate::twitch::TokenInfo) -> Self {
        Self {
            token: info.token,
            login: info.login,
            client: info.client_id,
            refresh: info.refresh_token,
            user_id: info.user_id,
        }
    }
}

impl Login {
    fn valid(&self) -> bool {
        let legacy = self.refresh.is_empty() && self.user_id.is_empty();
        let valid_id = (1..=64).contains(&self.user_id.len()) && self.user_id.bytes().all(|b| b.is_ascii_digit());
        !self.token.trim().is_empty() && self.token.len() <= 8192
            && self.login.len() <= 1024 && self.client.len() <= 1024
            && !self.token.bytes().any(|b| b.is_ascii_control())
            && self.refresh.len() <= 8192
            && (self.refresh.is_empty() || !self.refresh.trim().is_empty())
            && !self.refresh.chars().any(char::is_control)
            && (legacy || valid_id)
    }
}

#[derive(PartialEq, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Envelope {
    format: String,
    data: String,
}
impl Envelope {
    fn to_bytes(&self) -> io::Result<Vec<u8>> {
        if self.format != VERSION || self.data.is_empty() || self.data.len() > MAX_BLOB * 2 || !self.data.len().is_multiple_of(2) {
            return Err(invalid());
        }
        let nibble = |b| match b { b'0'..=b'9' => Ok(b - b'0'), b'a'..=b'f' => Ok(b - b'a' + 10), _ => Err(invalid()) };
        self.data.as_bytes().chunks_exact(2).map(|p| Ok(nibble(p[0])? * 16 + nibble(p[1])?)).collect()
    }
    fn from_bytes(bytes: Vec<u8>) -> io::Result<Self> {
        if bytes.is_empty() || bytes.len() > MAX_BLOB { return Err(invalid()); }
        let alphabet = b"0123456789abcdef";
        let mut data = String::with_capacity(bytes.len() * 2);
        for b in bytes { data.push(alphabet[(b >> 4) as usize] as char); data.push(alphabet[(b & 15) as usize] as char); }
        Ok(Self { format: VERSION.into(), data })
    }
}

#[derive(PartialEq, Clone, Default)]
pub(crate) enum Status {
    #[default]
    Empty,
    Saved(Envelope),
    Locked(Envelope),
    Blocked,
}

impl Status {
    pub(super) fn insert(&self, document: &mut Value) -> io::Result<()> {
        match self {
            Self::Saved(blob) | Self::Locked(blob) => document[KEY] = serde_json::to_value(blob)?,
            Self::Blocked => return Err(unavailable()),
            Self::Empty => {}
        }
        Ok(())
    }

    pub(crate) fn account_notice(&self) -> Option<&'static str> {
        match self {
            Self::Locked(_) => Some(crate::t("Сохранённое подключение недоступно в этом профиле Windows. Можно подключить аккаунт заново или вернуть профиль на прежнее место.")),
            Self::Blocked => Some(crate::t("Защита токена недоступна или файл настроек повреждён. Исходный файл не изменён. Локальные клипы работают без Twitch.")),
            _ => None,
        }
    }

    pub(crate) fn can_connect(&self) -> bool { cfg!(windows) && !matches!(self, Self::Blocked) }
}

pub(super) fn unavailable() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported,
        crate::t("Защита токена Twitch недоступна. Исходный файл не изменён. Для переноса используй тот же аккаунт Windows или открой отдельный профиль без Twitch."))
}

fn invalid() -> io::Error {
    // No errors in this module can include JSON, a token, an Authorization header or a path.
    io::Error::new(io::ErrorKind::InvalidData, crate::t("Формат защищённого подключения Twitch не распознан. Исходный файл не изменён."))
}

pub(super) trait Protector {
    fn protect(&self, profile: &Path, clear: &[u8]) -> io::Result<Vec<u8>>;
    fn unprotect(&self, profile: &Path, sealed: &[u8]) -> io::Result<Vec<u8>>;
}
pub(super) struct System;

#[cfg(any(test, windows))]
pub(super) fn profile_binding_path(profile: &Path) -> io::Result<std::path::PathBuf> {
    let path = if profile.exists() { profile.canonicalize()? } else {
        profile.parent().ok_or_else(invalid)?.canonicalize()?
            .join(profile.file_name().ok_or_else(invalid)?)
    };
    Ok(super::path_key(&path))
}

#[cfg(not(windows))]
impl Protector for System {
    fn protect(&self, _: &Path, _: &[u8]) -> io::Result<Vec<u8>> { Err(unavailable()) }
    fn unprotect(&self, _: &Path, _: &[u8]) -> io::Result<Vec<u8>> { Err(unavailable()) }
}

#[cfg(windows)]
mod dpapi {
    use super::*;
    use sha2::{Digest, Sha256};
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    // Normalize aliases with the actual parent path. A staged legacy copy binds
    // to the final profile name, not to its random temporary directory.
    fn binding(profile: &Path) -> io::Result<[u8; 32]> {
        let root = profile_binding_path(profile)?;
        let mut sha = Sha256::new();
        sha.update(b"FastClipper/Twitch/current-user/profile/v1\0");
        sha.update(root.as_os_str().as_encoded_bytes());
        Ok(sha.finalize().into())
    }

    #[derive(Default)]
    struct Allocation(CRYPT_INTEGER_BLOB);
    impl Drop for Allocation {
        fn drop(&mut self) {
            if !self.0.pbData.is_null() {
                // DPAPI owns the allocation until LocalFree; our Vec is a copy.
                unsafe { let _ = LocalFree(HLOCAL(self.0.pbData.cast())); }
            }
        }
    }

    fn blob(bytes: &[u8]) -> io::Result<CRYPT_INTEGER_BLOB> {
        let cb_data = u32::try_from(bytes.len()).map_err(|_| invalid())?;
        // Despite DATA_BLOB's historical mutable pointer, the Win32 calls
        // take these blobs as const and treat their buffers as input only.
        Ok(CRYPT_INTEGER_BLOB { cbData: cb_data, pbData: bytes.as_ptr().cast_mut() })
    }

    pub(super) fn call(profile: &Path, data: &[u8], protect: bool, max:usize) -> io::Result<Vec<u8>> {
        if data.is_empty() || data.len()>max {return Err(invalid());}
        let entropy = binding(profile).map_err(|_| unavailable())?;
        let entropy = blob(&entropy)?;
        let input = blob(data)?;
        let mut result = Allocation::default();
        // No LOCAL_MACHINE flag (Windows account scope) and no prompts.
        unsafe {
            if protect {
                CryptProtectData(&input, windows::core::PCWSTR::null(), Some(&entropy), None, None,
                    CRYPTPROTECT_UI_FORBIDDEN, &mut result.0)
            } else {
                CryptUnprotectData(&input, None, Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut result.0)
            }
        }.map_err(|_| unavailable())?;
        let count = result.0.cbData as usize;
        if result.0.pbData.is_null() || count == 0 || count > max { return Err(invalid()); }
        // The successful call returned count initialized bytes, released by Allocation.
        Ok(unsafe { std::slice::from_raw_parts(result.0.pbData, count) }.to_vec())
    }

    impl Protector for System {
        fn protect(&self, profile: &Path, clear: &[u8]) -> io::Result<Vec<u8>> { call(profile, clear, true, MAX_BLOB) }
        fn unprotect(&self, profile: &Path, sealed: &[u8]) -> io::Result<Vec<u8>> { call(profile, sealed, false, MAX_BLOB) }
    }
}

pub(super) fn seal(protection: &impl Protector, profile: &Path, login: &Login) -> io::Result<Envelope> {
    if !login.valid() { return Err(invalid()); }
    let bytes = serde_json::to_vec(login).map_err(|_| invalid())?;
    let encrypted = protection.protect(profile, &bytes)?;
    Envelope::from_bytes(encrypted)
}

fn open(protection: &impl Protector, profile: &Path, envelope: &Envelope) -> io::Result<Login> {
    let sealed = envelope.to_bytes()?;
    let bytes = protection.unprotect(profile, &sealed)?;
    let login: Login = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if !login.valid() { return Err(invalid()); }
    Ok(login)
}

struct Fields {
    legacy: Option<Login>,
    present: bool,
    envelope: Option<Envelope>,
}
fn extract(document: &mut Value) -> io::Result<Fields> {
    let Some(fields) = document.as_object_mut() else { return Err(invalid()); };
    // Always remove the raw values, including malformed ones, before parsing any field.
    let marker = fields.remove(KEY);
    let raw = FIELDS.map(|key| fields.remove(key));
    let present = raw.iter().any(Option::is_some);
    // Only the original three fields existed in plaintext profiles. Never
    // attach an unprotected refresh token or account ID to a legacy login.
    let [token, login, client, _, _] = raw;
    let from_text = |value| match value { Some(Value::String(s)) => Ok(s), None => Ok(String::new()), _ => Err(invalid()) };
    let token = from_text(token)?;
    let login = from_text(login)?;
    let client = from_text(client)?;
    let legacy = if token.is_empty() { None } else {
        let login = Login { token, login, client, ..Default::default() };
        if !login.valid() { return Err(invalid()); }
        Some(login)
    };
    let envelope = marker.map(|raw| {
        let envelope: Envelope = serde_json::from_value(raw).map_err(|_| invalid())?;
        envelope.to_bytes()?;
        Ok::<Envelope, io::Error>(envelope)
    }).transpose()?;
    Ok(Fields { legacy, present, envelope })
}

fn read_doc(path: &Path) -> io::Result<Option<Value>> {
    // Match the profile importer: never follow a link when looking for the
    // old config. A standard Windows file or a regular Unix file is expected.
    match path.symlink_metadata() {
        Ok(meta) if meta.file_type().is_file() => {
            let bytes = std::fs::read(path)?;
            serde_json::from_slice(&bytes).map(Some).map_err(|_| invalid())
        }
        Ok(_) => Err(invalid()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// On a normal load an old token isn't returned to the caller until DPAPI and
/// the atomic replacement have both succeeded. When blocked, only the original
/// on-disk file contains the old token; do not overwrite it with preferences.
pub(super) fn load(path: &Path, raw: &mut Value, protection: &impl Protector) -> (Status, Option<Login>) {
    let Ok(fields) = extract(raw) else { return (Status::Blocked, None); };
    let Some(profile) = path.parent() else { return (Status::Blocked, None); };
    let (envelope, login) = if let Some(envelope) = fields.envelope {
        match open(protection, profile, &envelope) {
            Ok(login) => (Some(envelope), Some(login)),
            Err(_) if !fields.present => return (Status::Locked(envelope), None),
            Err(_) => return (Status::Blocked, None),
        }
    } else if let Some(login) = fields.legacy {
        let Ok(envelope) = seal(protection, profile, &login) else { return (Status::Blocked, None); };
        (Some(envelope), Some(login))
    } else { (None, None) };
    let status = envelope.map_or(Status::Empty, Status::Saved);
    if fields.present {
        let mut cleaned = raw.clone();
        if status.insert(&mut cleaned).and_then(|_| super::write_json(path, &cleaned)).is_err() {
            return (Status::Blocked, None);
        }
    }
    (status, login)
}

/// The old profile may already contain an envelope. Decrypt only from its
/// source binding and re-encrypt for the destination; never copy a config as bytes.
pub(super) fn copy_legacy_config(old: &Path, stage: &Path, destination: &Path, protection: &impl Protector) -> io::Result<()> {
    let Some(mut raw) = read_doc(&old.join("config.json"))? else { return Ok(()); };
    let fields = extract(&mut raw)?;
    let login = match fields.envelope {
        Some(envelope) => Some(open(protection, old, &envelope)?),
        None => fields.legacy,
    };
    if let Some(login) = login {
        Status::Saved(seal(protection, destination, &login)?).insert(&mut raw)?;
    }
    super::write_json(&stage.join("config.json"), &raw)
}

/// It is safe to sanitize the sibling legacy profile only after its complete
/// destination was committed. If inaccessible, preserve the original and retry.
pub(super) fn sanitize_legacy(old: &Path, protection: &impl Protector) -> io::Result<()> {
    let path = old.join("config.json");
    let Some(mut raw) = read_doc(&path)? else { return Ok(()); };
    let fields = extract(&mut raw)?;
    if !fields.present { return Ok(()); }
    let envelope = match fields.envelope {
        Some(envelope) => { open(protection, old, &envelope)?; Some(envelope) }
        None => fields.legacy.as_ref().map(|login| seal(protection, old, login)).transpose()?,
    };
    envelope.map_or(Status::Empty, Status::Saved).insert(&mut raw)?;
    super::write_json(&path, &raw)
}

/// Original copies stay in the old folder. Skip legacy and atomic-write
/// config snapshots (including crash-left .fc-*.tmp) during recursive import.
pub(super) fn snapshot_name(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy().to_ascii_lowercase();
    let config = name.trim_start_matches('.');
    config == "config" || config.starts_with("config.") || config.starts_with("config-")
        || config.starts_with("config_") || (name.starts_with(".fc-") && name.ends_with(".tmp"))
}
