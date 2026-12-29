//! Installed-app OAuth. The browser only returns an ephemeral PKCE code.
//! Client secrets live on the exchange service, never in the executable.
use super::*;
use super::{
    accounts::Grant,
    transport::{Net, Transport, required},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use url::Url;

pub(super) struct Config {
    pub site: Platform,
    pub client: String,
    endpoint: &'static str,
}
pub(super) fn local_broker(url: &str) -> bool {
    option_env!("FC_SHARE_LOCAL_TEST") == Some("1")
        && option_env!("FC_SHARE_EXCHANGE") == Some(url)
        && url == "http://127.0.0.1:36491/exchange"
}

// Only the separate developer build reads public client identifiers at
// startup. No env/CLI switch can redirect a production user's credentials.
fn development_client(site: Platform, endpoint: &str) -> Option<&'static str> {
    if !local_broker(endpoint) {
        return None;
    }
    static PUBLIC: [std::sync::OnceLock<Option<String>>; 2] =
        [const { std::sync::OnceLock::new() }; 2];
    PUBLIC[site.index()]
        .get_or_init(|| {
            std::env::var(match site {
                Platform::YouTube => "FC_GOOGLE_CLIENT_ID",
                Platform::TikTok => "FC_TIKTOK_CLIENT_KEY",
            })
            .ok()
        })
        .as_deref()
}

impl Config {
    pub fn for_site(site: Platform) -> Option<Self> {
        #[cfg(fc_publish_dev)]
        if let Some(client) = super::setup::developer::public_id(site) {
            return Some(Self { site, client, endpoint: "private-pipe" });
        }
        let endpoint = option_env!("FC_SHARE_EXCHANGE")?;
        let client = match site {
            Platform::YouTube => option_env!("FC_GOOGLE_CLIENT_ID"),
            Platform::TikTok => option_env!("FC_TIKTOK_CLIENT_KEY"),
        }
        .or_else(|| development_client(site, endpoint))?
        .trim();
        if client.is_empty()
            || client.len() > 256
            || !client
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))
        {
            return None;
        }
        let url = Url::parse(endpoint).ok()?;
        if (url.scheme() != "https" && !local_broker(endpoint))
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.query().is_some()
        {
            return None;
        }
        Some(Self {
            site,
            client: client.to_owned(),
            endpoint,
        })
    }
    pub fn binding(&self) -> String {
        format!("{}|{}", self.client, self.endpoint)
    }
    pub fn private_only(&self) -> bool {
        self.site == Platform::TikTok && option_env!("FC_TIKTOK_AUDITED") != Some("1")
    }
    fn start_url(&self, redirect: &str, state: &str, verifier: &str) -> Url {
        let hash = Sha256::digest(verifier.as_bytes());
        let (base, challenge) = match self.site {
            Platform::YouTube => (
                "https://accounts.google.com/o/oauth2/v2/auth",
                URL_SAFE_NO_PAD.encode(hash),
            ),
            Platform::TikTok => (
                "https://www.tiktok.com/v2/auth/authorize/",
                format!("{hash:x}"),
            ),
        };
        let mut u = Url::parse(base).unwrap();
        {
            let mut query = u.query_pairs_mut();
            query
                .append_pair("redirect_uri", redirect)
                .append_pair("response_type", "code")
                .append_pair("state", state)
                .append_pair("code_challenge", &challenge)
                .append_pair("code_challenge_method", "S256");
            match self.site {
                Platform::YouTube => {
                    query.append_pair("client_id",&self.client)
                        .append_pair("scope","https://www.googleapis.com/auth/youtube.upload https://www.googleapis.com/auth/youtube.readonly")
                        .append_pair("access_type","offline").append_pair("prompt","select_account consent");
                }
                Platform::TikTok => {
                    query
                        .append_pair("client_key", &self.client)
                        .append_pair("scope", "user.info.basic,video.publish");
                }
            }
        }
        u
    }
}
pub(super) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn random_key() -> Result<String, String> {
    let mut key = [0u8; 32];
    SystemRandom::new()
        .fill(&mut key)
        .map_err(|_| crate::t("Не удалось начать вход."))?;
    Ok(URL_SAFE_NO_PAD.encode(key))
}
fn callback(
    target: &str,
    expected_path: &str,
    expected_state: &str,
) -> Option<Result<String, String>> {
    if target.len() > 8192
        || !target.starts_with('/')
        || target.starts_with("//")
        || target.contains('#')
    {
        return None;
    }
    let u = Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    if u.path() != expected_path {
        return None;
    }
    let mut state = None;
    let mut code = None;
    let mut error = false;
    for (name, value) in u.query_pairs() {
        match name.as_ref() {
            "state" if state.is_none() => state = Some(value),
            "code" if code.is_none() => code = Some(value),
            "state" | "code" => return None,
            "error" => error = true,
            _ => {}
        }
    }
    if state.as_deref() != Some(expected_state) {
        return None;
    }
    if error {
        return Some(Err(crate::t("Вход отменён. Аккаунт не подключён.").into()));
    }
    let code = code
        .filter(|s| !s.trim().is_empty() && s.len() <= 4096 && !s.chars().any(char::is_control))?;
    Some(Ok(code.into_owned()))
}

fn browser_return(
    mut stream: TcpStream,
    port: u16,
    path: &str,
    state: &str,
) -> Option<Result<String, String>> {
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .ok()?;
    let mut data = BufReader::new((&stream).take(16_384));
    let mut line = String::new();
    data.read_line(&mut line).ok()?;
    let mut words = line.split_ascii_whitespace();
    if words.next() != Some("GET") {
        return None;
    }
    let target = words.next()?.to_owned();
    let mut host = false;
    let start = Instant::now();
    loop {
        line.clear();
        if data.read_line(&mut line).ok()? == 0 || start.elapsed() > Duration::from_secs(3) {
            return None;
        }
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("host")
        {
            if host || value.trim() != format!("127.0.0.1:{port}") {
                return None;
            }
            host = true;
        }
    }
    let value = if host {
        callback(&target, path, state)
    } else {
        None
    };
    let (status, text) = match &value {
        Some(Ok(_)) => (
            "200 OK",
            "Вернись в FastClipper, чтобы завершить подключение. / Return to FastClipper to finish signing in.",
        ),
        Some(Err(_)) => ("200 OK", "Вход отменён. / Sign-in cancelled."),
        None => (
            "400 Bad Request",
            "Эта ссылка не подходит. / Invalid sign-in link.",
        ),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
    value
}
pub(super) fn connect(
    config: &Config,
    ctx: egui::Context,
    stop: &AtomicBool,
) -> Result<Grant, String> {
    let unavailable = crate::t("Не удалось открыть локальное окно входа.");
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|_| unavailable)?;
    let port = listener.local_addr().map_err(|_| unavailable)?.port();
    listener.set_nonblocking(true).map_err(|_| unavailable)?;
    let path = match config.site {
        Platform::TikTok => "/callback/",
        Platform::YouTube => "/",
    };
    let redirect = format!("http://127.0.0.1:{port}{path}");
    let state = random_key()?;
    let verifier = random_key()?;
    let url = config.start_url(&redirect, &state, &verifier);
    if stop.load(Ordering::Acquire) {
        return Err(crate::t("Вход отменён.").into());
    }
    ctx.open_url(egui::OpenUrl::new_tab(url.to_string()));
    ctx.request_repaint();
    let start = Instant::now();
    let code = loop {
        if stop.load(Ordering::Acquire) {
            return Err(crate::t("Вход отменён.").into());
        }
        if start.elapsed() >= Duration::from_secs(240) {
            return Err(crate::t("Время входа истекло. Подключи аккаунт ещё раз.").into());
        }
        match listener.accept() {
            Ok((socket, peer)) if peer.ip().is_loopback() => {
                if let Some(answer) = browser_return(socket, port, path, &state) {
                    break answer?;
                }
            }
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(80))
            }
            Err(_) => return Err(unavailable.into()),
        }
    };
    drop(listener);
    if stop.load(Ordering::Acquire) {
        return Err(crate::t("Вход отменён.").into());
    }
    exchange(
        &Net,
        config,
        json!({"grant_type":"authorization_code","code":code,
        "redirect_uri":redirect,"code_verifier":verifier}),
        None,
    )
}
pub(super) fn refresh(
    http: &impl Transport,
    config: &Config,
    old: &Grant,
) -> Result<Grant, String> {
    exchange(
        http,
        config,
        json!({"grant_type":"refresh_token","refresh_token":old.refresh}),
        Some(old),
    )
}
fn send_to_gateway(
    http: &impl Transport, config: &Config, body: Value,
) -> Result<super::transport::Response, String> {
    #[cfg(fc_publish_dev)]
    if config.endpoint == "private-pipe" {
        return super::setup::developer::send(config, &body);
    }
    http.request(config.endpoint, None, super::transport::Payload::Json(body))
}
pub(super) fn revoke(http: &impl Transport, config: &Config, grant: &Grant) -> Result<(), String> {
    let token = match config.site {
        Platform::YouTube => &grant.refresh,
        Platform::TikTok => &grant.access,
    };
    let body = json!({"platform":config.site,"client_id":config.client,"grant_type":"revoke","token":token});
    let response = send_to_gateway(http, config, body)?;
    if !response.success().is_ok() || response.data["revoked"].as_bool() != Some(true) {
        return Err(crate::t("Не удалось отозвать доступ на площадке. Повтори попытку или отключи аккаунт в настройках площадки.").into());
    }
    Ok(())
}
fn exchange(
    http: &impl Transport,
    config: &Config,
    mut body: Value,
    old: Option<&Grant>,
) -> Result<Grant, String> {
    body["platform"] = json!(config.site);
    body["client_id"] = json!(config.client);
    let response = send_to_gateway(http, config, body)?;
    if response.code == 400 || response.code == 401 || response.code == 403 {
        return Err(crate::t(
            "Площадка не подтвердила доступ. Подключи аккаунт заново и проверь разрешения.",
        )
        .into());
    }
    response.success()?;
    let access = required(&response.data, "/access_token")?;
    let refresh = required(&response.data, "/refresh_token").or_else(|_| {
        old.map(|v| v.refresh.clone())
            .ok_or(crate::t("Сервис не выдал длительный доступ. Повтори вход."))
    })?;
    let ttl = response.data["expires_in"]
        .as_u64()
        .filter(|n| *n > 0 && *n <= 31_536_000)
        .ok_or(crate::t("Неизвестный срок входа."))?;
    Ok(Grant {
        access,
        refresh,
        expires: now() + ttl,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callbacks_are_single_use_shape_and_match_local_flow() {
        for target in [
            "/?state=bad&code=x",
            "/x?state=a&code=x",
            "/?state=a&code=x&code=y",
            "/?state=a&state=a&code=x",
            "//127.0.0.1/?state=a&code=x",
            "/?state=a&code=",
        ] {
            assert!(callback(target, "/", "a").is_none());
        }
        assert_eq!(
            callback("/?code=a%2Bb&state=state", "/", "state")
                .unwrap()
                .unwrap(),
            "a+b"
        );
        assert!(
            callback("/callback/?state=b&error=access_denied", "/callback/", "b")
                .unwrap()
                .is_err()
        );
    }
    #[test]
    fn proof_keys_obey_each_platform_format_without_exposing_verifier() {
        for site in Platform::ALL {
            let v = random_key().unwrap();
            let c = Config {
                site,
                client: "test".into(),
                endpoint: "https://example.test/authorize",
            };
            let u = c.start_url("http://127.0.0.1:3210/", "csrf", &v);
            assert!(!u.as_str().contains(&v));
            let q: HashMap<_, _> = u.query_pairs().collect();
            assert_eq!(
                q["code_challenge"].len(),
                if site == Platform::YouTube { 43 } else { 64 }
            );
            assert_eq!(q["state"], "csrf");
        }
    }
}
