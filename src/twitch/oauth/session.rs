use super::{APP_ID, AtomicBool, Failure, Ordering, Result, SCOPE, TokenInfo, provider};
use crate::store::{Config, Shared};
use std::sync::Mutex;

/// A request must never switch identities underneath a pending clip.
#[derive(Clone)]
pub(crate) struct Snapshot {
    pub(crate) access: String,
    pub(crate) client: String,
    pub(super) user_id: String,
    pub(super) refresh: String,
}

impl Snapshot {
    pub(crate) fn from_cfg(cfg: &Config) -> Self {
        Self {
            access: cfg.token.clone(),
            client: cfg.token_client.clone(),
            user_id: cfg.token_user_id.clone(),
            refresh: cfg.token_refresh.clone(),
        }
    }

    pub(crate) fn matches(&self, cfg: &Config) -> bool {
        self.access == cfg.token
            && self.client == cfg.token_client
            && self.user_id == cfg.token_user_id
            && self.refresh == cfg.token_refresh
    }

    pub(crate) fn managed(&self) -> bool {
        self.client == APP_ID && !self.user_id.is_empty() && !self.refresh.is_empty()
    }
}

pub(super) fn check_or_renew(
    previous: &Snapshot,
    rejected: bool,
    validate: impl FnOnce(&str) -> Result<Option<TokenInfo>>,
    rotate: impl FnOnce(&str) -> Result<TokenInfo>,
) -> Result<Option<TokenInfo>> {
    if !rejected && let Some(info) = validate(&previous.access)? {
        if info.client_id != previous.client
            || info.login.is_empty()
            || !info.scopes.iter().any(|scope| scope == SCOPE)
            || (previous.managed() && (info.user_id != previous.user_id || info.scopes.len() != 1))
        {
            return Err(Failure::Reconnect);
        }
        return Ok(None);
    }
    if !previous.managed() {
        return Err(Failure::Reconnect);
    }
    let next = rotate(&previous.refresh)?;
    provider::verify_pair(&next, Some(&previous.user_id))?;
    Ok(Some(next))
}

#[derive(Default)]
pub(crate) struct Session {
    // All stream workers share one rotation gate. Never hold the profile
    // lock during a call to Twitch or while waiting for this gate.
    rotation: Mutex<()>,
    reconnect: AtomicBool,
}

impl Session {
    pub(crate) fn needs_login(&self) -> bool {
        self.reconnect.load(Ordering::Acquire)
    }
    pub(crate) fn reset(&self) {
        self.reconnect.store(false, Ordering::Release);
    }

    pub(crate) fn ensure(
        &self,
        store: &Shared,
        previous: &Snapshot,
        rejected: bool,
    ) -> Result<Snapshot> {
        self.update(store, previous, || {
            check_or_renew(previous, rejected, provider::validate, |refresh| {
                provider::renew(refresh, &previous.user_id)
            })
        })
    }

    fn update(
        &self,
        store: &Shared,
        previous: &Snapshot,
        check: impl FnOnce() -> Result<Option<TokenInfo>>,
    ) -> Result<Snapshot> {
        let _guard = self.rotation.lock().unwrap_or_else(|e| e.into_inner());
        if !previous.matches(&store.lock().unwrap().cfg) {
            return Err(Failure::Changed);
        }
        if self.needs_login() {
            return Err(Failure::Reconnect);
        }
        let reply = check();
        let mut current = store.lock().unwrap();
        if !previous.matches(&current.cfg) {
            return Err(Failure::Changed);
        }
        match reply {
            Ok(Some(next)) => {
                current.connect_twitch(next).map_err(|_| Failure::Storage)?;
                Ok(Snapshot::from_cfg(&current.cfg))
            }
            Ok(None) => Ok(previous.clone()),
            Err(e) => {
                if matches!(e, Failure::Reconnect | Failure::Denied) {
                    self.reconnect.store(true, Ordering::Release);
                }
                Err(e)
            }
        }
    }
}

#[derive(Debug)]
pub(crate) enum Reject {
    Unauthorized,
    Other(String),
}

impl From<String> for Reject {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}
impl From<&str> for Reject {
    fn from(message: &str) -> Self {
        Self::Other(message.into())
    }
}
impl std::fmt::Display for Reject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unauthorized => Failure::Reconnect.message(),
            Self::Other(message) => message,
        })
    }
}

/// A network error may mean Twitch already created the clip. Only an explicit
/// 401 proves it was refused before creation, so only that permits one retry.
pub(crate) fn publish_with_grant<T>(
    current: &Snapshot,
    mut post: impl FnMut(&Snapshot) -> Result<T, Reject>,
    renew: impl FnOnce() -> Result<Snapshot>,
) -> Result<(T, Snapshot), Reject> {
    match post(current) {
        Ok(value) => Ok((value, current.clone())),
        Err(Reject::Unauthorized) => {
            let next = renew().map_err(|e| Reject::Other(e.message().to_string()))?;
            post(&next).map(|value| (value, next))
        }
        Err(e) => Err(e),
    }
}
