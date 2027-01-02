//! Network boundary for public-client OAuth. Never surface provider payloads.
use super::{APP_ID, Duration, Failure, Result, SCOPE, TokenInfo};
use serde::Deserialize;
use std::io::Read;

const TOKEN: &str = "https://id.twitch.tv/oauth2/token";
const REVOKE: &str = "https://id.twitch.tv/oauth2/revoke";

pub(super) fn form(pairs: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs.iter().copied())
        .finish()
}

pub(super) fn refresh_form(value: &str) -> String {
    form(&[
        ("client_id", APP_ID),
        ("grant_type", "refresh_token"),
        ("refresh_token", value),
    ])
}

fn post(endpoint: &'static str, body: &str) -> Result<ureq::http::Response<ureq::Body>> {
    super::super::agent()
        .post(endpoint)
        .config()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(12)))
        .build()
        .header("Content-Type", "application/x-www-form-urlencoded")
        .send(body.as_bytes())
        .map_err(|_| Failure::Unavailable)
}

#[derive(Deserialize)]
pub(super) struct Grant {
    pub(super) access_token: String,
    pub(super) refresh_token: String,
    token_type: String,
}

fn usable(raw: &str) -> bool {
    !raw.is_empty() && raw.len() <= 8192 && raw.bytes().all(|v| v.is_ascii_graphic())
}

pub(super) fn decode_grant(code: u16, bytes: &[u8]) -> Result<Grant> {
    match code {
        200 => (),
        400 | 401 => return Err(Failure::Reconnect),
        _ => return Err(Failure::Unavailable),
    }
    let g: Grant = serde_json::from_slice(bytes).map_err(|_| Failure::Unavailable)?;
    if !usable(&g.access_token)
        || !usable(&g.refresh_token)
        || !g.token_type.eq_ignore_ascii_case("bearer")
    {
        return Err(Failure::Unavailable);
    }
    Ok(g)
}

pub(super) fn verify_pair(info: &TokenInfo, expected: Option<&str>) -> Result<()> {
    if info.client_id != APP_ID
        || info.login.is_empty()
        || !usable(&info.token)
        || !usable(&info.refresh_token)
        || info.user_id.is_empty()
        || info.user_id.len() > 64
        || !info.user_id.bytes().all(|c| c.is_ascii_digit())
        || expected.is_some_and(|id| id != info.user_id)
    {
        return Err(Failure::Reconnect);
    }
    if info.scopes.as_slice() != [SCOPE] {
        return Err(Failure::Denied);
    }
    Ok(())
}

pub(super) fn validate(value: &str) -> Result<Option<TokenInfo>> {
    super::super::validate_token(value).map_err(|_| Failure::Unavailable)
}

pub(super) fn exchange(body: &str, expected: Option<&str>) -> Result<TokenInfo> {
    let mut res = post(TOKEN, body)?;
    let status = res.status().as_u16();
    let mut bytes = Vec::new();
    if status == 200 {
        res.body_mut()
            .as_reader()
            .take(32 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|_| Failure::Unavailable)?;
    }
    let grant = decode_grant(status, &bytes)?;
    let mut info = validate(&grant.access_token)?.ok_or(Failure::Reconnect)?;
    info.refresh_token = grant.refresh_token;
    verify_pair(&info, expected)?;
    Ok(info)
}

pub(super) fn renew(refresh: &str, user_id: &str) -> Result<TokenInfo> {
    exchange(&refresh_form(refresh), Some(user_id))
}

// Only for tokens created by this app. A local disconnect does not depend on
// the network and never revokes somebody else's legacy client.
pub(crate) fn revoke(access: &str) {
    if usable(access) {
        let _ = post(REVOKE, &form(&[("client_id", APP_ID), ("token", access)]));
    }
}
