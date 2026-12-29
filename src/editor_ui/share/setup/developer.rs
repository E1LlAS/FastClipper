//! Only the developer's isolated profile can store a sandbox client. The
//! application secret is never part of a distributed binary or its arguments.
//! The private broker runs the same code as the deployed HTTPS endpoint.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{self, Read, Write};
use std::process::{Command, Stdio};

const PREFIX: &[u8] = b"FastClipper/private-oauth-client/v1\0";
const BROKER: &str = concat!(
    include_str!("../../../../tools/publish-auth/exchange.mjs"),
    "\n",
    include_str!("../../../../tools/publish-auth/pipe.mjs")
);
const BAD: &str = "Проверь данные приложения в кабинете разработчика.";
const STORE: &str = "Не удалось открыть ключи тестового приложения.";
const NODE: &str = "Для локальной проверки нужен Node.js 22 или новее в Program Files.";

#[derive(Serialize, Deserialize)]
struct Client {
    id: String,
    secret: String,
}
fn path(site: Platform) -> PathBuf {
    store::app_dir().join(match site {
        Platform::YouTube => "dev-youtube-client.dat",
        Platform::TikTok => "dev-tiktok-client.dat",
    })
}
fn runtime() -> Result<PathBuf, String> {
    let Some(base) = std::env::var_os("ProgramFiles") else { return Err(crate::t(NODE).into()); };
    let exe = PathBuf::from(base).join("nodejs").join("node.exe");
    if !exe.is_absolute() || !exe.is_file() {
        return Err(crate::t(NODE).into());
    }
    Ok(exe)
}
fn load(site: Platform) -> io::Result<Option<Client>> {
    let Some(bytes) = store::read_connection(&path(site))? else { return Ok(None); };
    let text: String = serde_json::from_slice(&bytes)?;
    let blob = STANDARD.decode(text).map_err(|_|io::ErrorKind::InvalidData)?;
    let clear = store::connection_vault(&blob, false)?;
    let value = clear.strip_prefix(PREFIX).ok_or(io::ErrorKind::InvalidData)?;
    Ok(Some(serde_json::from_slice(value)?))
}
pub(in crate::editor_ui::share) fn public_id(site: Platform) -> Option<String> {
    Some(load(site).ok()??.id)
}
pub(in crate::editor_ui::share) fn clear() -> io::Result<()> {
    for site in Platform::ALL {
        if store::observed_connection(&path(site))?.is_some() {
            store::remove_document(&path(site))?;
        }
    }
    Ok(())
}
pub(in crate::editor_ui::share) fn clear_site(site: Platform) -> Result<(), String> {
    if accounts::labels()?.iter().any(|label|label.site==site) {
        return Err(crate::t("Сначала отключи аккаунты этой площадки.").into());
    }
    store::remove_document(&path(site)).map_err(|_|crate::t(STORE).into())
}
fn valid(site: Platform, id: &str, secret: &str) -> bool {
    (2..=256).contains(&id.len()) && id.bytes().all(|c|c.is_ascii_alphanumeric() || b"-._".contains(&c)) &&
    (site != Platform::YouTube || id.ends_with(".apps.googleusercontent.com")) &&
    (4..=1024).contains(&secret.len()) && secret.bytes().all(|c| c.is_ascii_graphic())
}
pub(in crate::editor_ui::share) fn save(site: Platform, id: &str, secret: &str) -> Result<(), String> {
    let id = id.trim();
    let secret = secret.trim();
    if !valid(site,id,secret) {
        return Err(crate::t(BAD).into());
    }
    runtime()?;
    if store::NO_SAVE.load(Ordering::Acquire) {
        return Err(crate::t(STORE).into());
    }
    if accounts::labels()?.iter().any(|label|label.site == site) {
        return Err(crate::t("Сначала отключи аккаунты этой площадки.").into());
    }
    let _observed = store::read_connection(&path(site)).map_err(|_|crate::t(STORE))?;
    let mut clear = PREFIX.to_vec();
    serde_json::to_writer(&mut clear, &Client { id: id.into(), secret: secret.into() }).map_err(|_|crate::t(STORE))?;
    let data = STANDARD.encode(store::connection_vault(&clear, true).map_err(|_|crate::t(STORE))?);
    store::write_json(&path(site), &data).map_err(|_|crate::t(STORE).to_owned())
}
pub(in crate::editor_ui::share) fn import(site: Platform, path: &Path) -> Result<(), String> {
    let error = crate::t(BAD);
    let mut bytes = vec![];
    std::fs::File::open(path).map_err(|_|error)?.take(65_537).read_to_end(&mut bytes).map_err(|_|error)?;
    if bytes.len() > 65_536 { return Err(error.into()); }
    let data: Value = serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes)).map_err(|_|error)?;
    let (keys, field) = match site {
        Platform::YouTube => (&data["installed"], "client_id"),
        Platform::TikTok => (&data, "client_key"),
    };
    save(site,keys[field].as_str().ok_or(error)?,keys["client_secret"].as_str().ok_or(error)?)
}
pub(in crate::editor_ui::share) fn send(config: &auth::Config, body: &Value) -> Result<transport::Response,String> {
    let error = crate::t("Не удалось запустить локальную проверку входа.");
    let client = load(config.site).map_err(|_|crate::t(STORE))?.filter(|c| c.id == config.client).ok_or(crate::t(STORE))?;
    let mut process = Command::new(runtime()?);
    process.env_clear();
    for var in ["SystemRoot","TEMP","TMP"] {
        if let Some(value) = std::env::var_os(var) { process.env(var,value); }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        process.creation_flags(0x0800_0000);
    }
    let mut child = process.args(["--input-type=module","--eval",BROKER])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().map_err(|_|error)?;
    let input = json!({"client":client.id,"secret":client.secret,"body":body});
    let sent = child.stdin.take().is_some_and(|mut pipe| {
        serde_json::to_writer(&mut pipe,&input).is_ok() && pipe.flush().is_ok()
    });
    let output = child.wait_with_output().map_err(|_|error)?;
    if !sent || !output.status.success() || output.stdout.len() > 32768 { return Err(error.into()); }
    let result: Value = serde_json::from_slice(&output.stdout).map_err(|_|error)?;
    let code = result["code"].as_u64().filter(|n|(100..=599).contains(n)).ok_or(error)? as u16;
    Ok(transport::Response{ code, data:result["data"].clone(), location:None, range:None })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_desktop_client_files_are_accepted() {
        assert!(valid(Platform::YouTube, "abc.apps.googleusercontent.com", "sample"));
        assert!(!valid(Platform::YouTube, "bad.example", "sample"));
        assert!(!valid(Platform::TikTok, "bad key", "sample"));
        assert!(!valid(Platform::TikTok, "key", "x\nother"));
    }
}
