//! The developer-only setup is excluded from distributed builds. Ordinary
//! creators only see the platform login and a concise disclosure.
use super::*;

#[cfg(fc_publish_dev)]
pub(super) mod developer;

#[derive(Default)]
pub(super) struct Setup {
    pub accepted: bool,
    #[cfg(fc_publish_dev)]
    pub editing: bool,
    #[cfg(fc_publish_dev)]
    pub key: String,
    #[cfg(fc_publish_dev)]
    pub secret: String,
}

pub(super) fn policy_url(path: &str) -> Option<String> {
    let mut url = url::Url::parse(option_env!("FC_PUBLISH_HOME")?).ok()?;
    if url.scheme() != "https" || url.host_str().is_none() || !url.username().is_empty()
        || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return None;
    }
    url.path_segments_mut().ok()?.pop_if_empty().push(path).push("");
    Some(url.into())
}
