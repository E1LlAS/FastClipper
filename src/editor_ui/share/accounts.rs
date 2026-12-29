//! Only labels leave this module for the UI. Access and refresh grants are
//! encrypted by the same Windows account/profile vault as other connections.
use super::transport::{Net, Transport};
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::io;
use std::sync::{LazyLock, Mutex, Weak};

// Rotate grants for the same channel in order. Other channels and the UI
// never wait for this one's network calls while holding the vault lock.
type Gates = std::collections::HashMap<(Platform, String), Weak<Mutex<()>>>;
static GATES: LazyLock<Mutex<Gates>> = LazyLock::new(Mutex::default);
fn gate(site: Platform, id: &str) -> Arc<Mutex<()>> {
    let mut gates = GATES.lock().unwrap_or_else(|e| e.into_inner());
    gates.retain(|_, g| g.strong_count() > 0);
    let slot = gates.entry((site, id.to_owned())).or_default();
    if let Some(active) = slot.upgrade() {
        return active;
    }
    let active = Arc::new(Mutex::new(()));
    *slot = Arc::downgrade(&active);
    active
}
fn read<R>(f: impl FnOnce(&Vault) -> Result<R, String>) -> Result<R, String> {
    let _vault = ACCOUNT_WRITE.lock().unwrap_or_else(|e| e.into_inner());
    f(&Vault::load()?)
}
fn edit(f: impl FnOnce(&mut Vault) -> Result<bool, String>) -> Result<(), String> {
    let _vault = ACCOUNT_WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let mut vault = Vault::load()?;
    if f(&mut vault)? {
        vault.save()?;
    }
    Ok(())
}

const PREFIX: &[u8] = b"FC-PUBLISH-1\0";
static ACCOUNT_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
const STORAGE: &str = "Не удалось прочитать или сохранить аккаунты в этом профиле Windows.";
pub(crate) fn account_path() -> PathBuf {
    store::app_dir().join("publish-accounts.dat")
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Grant {
    pub access: String,
    pub refresh: String,
    pub expires: u64,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Label {
    pub site: Platform,
    pub id: String,
    pub name: String,
}
pub(super) fn display_name(name: &str, id: &str, repeated: bool) -> String {
    if !repeated {
        return name.to_owned();
    }
    let tail = id
        .chars()
        .skip(id.chars().count().saturating_sub(6))
        .collect::<String>();
    format!("#{tail} · {name}")
}
#[derive(Serialize, Deserialize)]
struct Entry {
    label: Label,
    client: String,
    grant: Grant,
}
#[derive(Default, Serialize, Deserialize)]
struct Vault(Vec<Entry>);
impl Vault {
    fn load() -> Result<Self, String> {
        let Some(bytes) = store::read_connection(&account_path()).map_err(|_| STORAGE)? else {
            return Ok(Self::default());
        };
        Self::decode(&bytes).map_err(|_| STORAGE.into())
    }
    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let encoded: String = serde_json::from_slice(bytes)?;
        let encrypted = STANDARD
            .decode(encoded)
            .map_err(|_| io::ErrorKind::InvalidData)?;
        let clear = store::connection_vault(&encrypted, false)?;
        serde_json::from_slice(
            clear
                .strip_prefix(PREFIX)
                .ok_or(io::ErrorKind::InvalidData)?,
        )
        .map_err(Into::into)
    }
    fn save(&self) -> Result<(), String> {
        if store::NO_SAVE.load(Ordering::Acquire) {
            return Err(STORAGE.into());
        }
        if self.0.is_empty() {
            return store::remove_document(&account_path()).map_err(|_| STORAGE.into());
        }
        let mut clear = PREFIX.to_vec();
        serde_json::to_writer(&mut clear, self).map_err(|_| STORAGE)?;
        let data = STANDARD.encode(store::connection_vault(&clear, true).map_err(|_| STORAGE)?);
        if data.len() + 4 > 65536 {
            return Err(
                crate::t("В профиле слишком много подключений. Отключи ненужный аккаунт.").into(),
            );
        }
        store::write_json(&account_path(), &data).map_err(|_| STORAGE.into())
    }
    fn put(&mut self, site: Platform, client: String, user: &form::Creator, grant: Grant) {
        let label = Label {
            site,
            id: user.id.clone(),
            name: user.name.clone(),
        };
        self.0
            .retain(|entry| entry.label.site != site || entry.label.id != user.id);
        self.0.push(Entry {
            label,
            client,
            grant,
        });
    }
}
pub(crate) fn remove_accounts() -> io::Result<()> {
    let _vault = ACCOUNT_WRITE.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(fc_publish_dev)]
    super::setup::developer::clear()?;
    let path = account_path();
    if let Some(bytes) = store::observed_connection(&path)? {
        Vault::decode(&bytes)?;
        store::remove_document(&path)?;
    }
    Ok(())
}
pub(super) fn labels() -> Result<Vec<Label>, String> {
    read(|v| Ok(v.0.iter().map(|e| e.label.clone()).collect()))
}
pub(super) fn add(
    site: Platform,
    ctx: egui::Context,
    stop: &AtomicBool,
) -> Result<form::Creator, String> {
    add_matching(site, ctx, stop, None)
}

/// When reconnecting from a failed job, never bind a different creator or
/// persist a token for the wrong profile, even when display names coincide.
pub(super) fn add_matching(
    site: Platform,
    ctx: egui::Context,
    stop: &AtomicBool,
    expected: Option<&str>,
) -> Result<form::Creator, String> {
    let config =
        auth::Config::for_site(site).ok_or(crate::t("Сначала подключи сервис публикаций."))?;
    let grant = auth::connect(&config, ctx, stop)?;
    let creator = api::creator(&Net, site, &grant.access)?;
    if expected.is_some_and(|id| id != creator.id) {
        return Err(crate::t("Открыт другой аккаунт. Выбери нужный профиль заново.").into());
    }
    if stop.load(Ordering::Acquire) {
        return Err(crate::t("Подключение отменено.").into());
    }
    let account = gate(site, &creator.id);
    let _guard = account.lock().unwrap_or_else(|e| e.into_inner());
    if stop.load(Ordering::Acquire) {
        return Err(crate::t("Подключение отменено.").into());
    }
    edit(|vault| {
        vault.put(site, config.binding(), &creator, grant);
        Ok(true)
    })?;
    Ok(creator)
}
const GONE: &str = "Аккаунт недоступен. Подключи его заново.";
fn current(site: Platform, id: &str, binding: &str) -> Result<Grant, String> {
    read(|vault| {
        vault
            .0
            .iter()
            .find(|e| e.label.site == site && e.label.id == id && e.client == binding)
            .map(|e| e.grant.clone())
            .ok_or_else(|| GONE.to_owned())
    })
}

pub(super) fn remove(label: &Label, revoke: bool) -> Result<(), String> {
    let account = gate(label.site, &label.id);
    let _guard = account.lock().unwrap_or_else(|e| e.into_inner());
    if revoke {
        let config = auth::Config::for_site(label.site).ok_or(GONE)?;
        let grant = fresh_grant(&Net, &config, &label.id)?;
        auth::revoke(&Net, &config, &grant)?;
    }
    edit(|vault| {
        let old = vault.0.len();
        vault
            .0
            .retain(|e| e.label.site != label.site || e.label.id != label.id);
        Ok(vault.0.len() != old)
    })
}

fn fresh_grant(http: &impl Transport, config: &auth::Config, id: &str) -> Result<Grant, String> {
    let site = config.site;
    let binding = config.binding();
    let grant = current(site, id, &binding)?;
    if grant.expires > auth::now() + 180 {
        return Ok(grant);
    }
    let rotated = auth::refresh(http, config, &grant)?;
    edit(|vault| {
        let e = vault
            .0
            .iter_mut()
            .find(|e| {
                e.label.site == site && e.label.id == id && e.client == binding && e.grant == grant
            })
            .ok_or(GONE)?;
        e.grant = rotated.clone();
        Ok(true)
    })?;
    Ok(rotated)
}
pub(super) fn resolve(site: Platform, id: &str) -> Result<(form::Creator, Grant), String> {
    let config =
        auth::Config::for_site(site).ok_or(crate::t("Подключение к площадке не настроено."))?;
    let account = gate(site, id);
    let _guard = account.lock().unwrap_or_else(|e| e.into_inner());
    let grant = fresh_grant(&Net, &config, id)?;
    let creator = api::creator(&Net, site, &grant.access)?;
    if creator.id != id {
        return Err(crate::t("Открыт другой аккаунт. Выбери нужный профиль заново.").into());
    }
    let binding = config.binding();
    edit(|vault| {
        let entry = vault
            .0
            .iter_mut()
            .find(|e| {
                e.label.site == site && e.label.id == id && e.client == binding && e.grant == grant
            })
            .ok_or(GONE)?;
        if entry.label.name == creator.name {
            return Ok(false);
        }
        entry.label.name.clone_from(&creator.name);
        Ok(true)
    })?;
    Ok((creator, grant))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refresh_does_not_lock_a_second_channel_or_other_platform() {
        let a = gate(Platform::TikTok, "a");
        let _busy = a.lock().unwrap();
        assert!(gate(Platform::TikTok, "a").try_lock().is_err());
        assert!(gate(Platform::TikTok, "b").try_lock().is_ok());
        assert!(gate(Platform::YouTube, "a").try_lock().is_ok());
        assert!(ACCOUNT_WRITE.try_lock().is_ok());
    }
    #[test]
    fn channels_are_keyed_by_platform_and_stable_id_not_screen_name() {
        let mut v = Vault::default();
        for (site, id) in [
            (Platform::YouTube, "1"),
            (Platform::YouTube, "2"),
            (Platform::TikTok, "2"),
            (Platform::YouTube, "1"),
        ] {
            v.put(
                site,
                "app".into(),
                &form::Creator {
                    id: id.into(),
                    name: "Alex".into(),
                    ..Default::default()
                },
                Grant {
                    access: "test".into(),
                    refresh: "test".into(),
                    expires: 1,
                },
            );
        }
        assert_eq!(v.0.len(), 3);
        assert!(Vault::decode(b"[]").is_err());
    }
    #[cfg(windows)]
    #[test]
    fn windows_grants_round_trip_without_plaintext() {
        let mut clear = PREFIX.to_vec();
        serde_json::to_writer(&mut clear, &Vault::default()).unwrap();
        let data = STANDARD.encode(store::connection_vault(&clear, true).unwrap());
        assert!(!data.contains("FC-PUBLISH"));
        assert!(
            Vault::decode(&serde_json::to_vec(&data).unwrap())
                .unwrap()
                .0
                .is_empty()
        );
    }
}
