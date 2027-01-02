use super::{
    APP_ID, AtomicBool, Duration, Failure, Ordering, REDIRECT, Result, SCOPE, TokenInfo, provider,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::rand::{SecureRandom, SystemRandom};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener, TcpStream};
use std::time::Instant;

const MAX_HEADERS: usize = 16 * 1024;
const WAIT: Duration = Duration::from_secs(300);

pub(super) struct Request {
    pub(super) state: String,
    pub(super) verifier: String,
}

impl Request {
    pub(super) fn new() -> Result<Self> {
        let random = || {
            let mut value = [0; 32];
            SystemRandom::new()
                .fill(&mut value)
                .map_err(|_| Failure::Unavailable)?;
            Ok(URL_SAFE_NO_PAD.encode(value))
        };
        Ok(Self {
            state: random()?,
            verifier: random()?,
        })
    }

    pub(super) fn url(&self) -> String {
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(self.verifier.as_bytes()));
        let mut url = url::Url::parse("https://id.twitch.tv/oauth2/authorize").unwrap();
        url.query_pairs_mut().extend_pairs([
            ("client_id", APP_ID),
            ("redirect_uri", REDIRECT),
            ("response_type", "code"),
            ("scope", SCOPE),
            ("state", &self.state),
            ("force_verify", "true"),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ]);
        url.into()
    }

    pub(super) fn exchange_form(&self, code: &str) -> String {
        provider::form(&[
            ("grant_type", "authorization_code"),
            ("client_id", APP_ID),
            ("redirect_uri", REDIRECT),
            ("code", code),
            ("code_verifier", &self.verifier),
        ])
    }
}

pub(crate) struct SignIn {
    request: Request,
    sockets: Vec<TcpListener>,
}

impl SignIn {
    pub(crate) fn start() -> Result<Self> {
        let request = Request::new()?;
        // Reserve both ways a browser can resolve localhost before opening it.
        // Never start the flow if another application already uses the callback.
        let mut sockets = vec![];
        for ip in [
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(Ipv6Addr::LOCALHOST),
        ] {
            match TcpListener::bind((ip, 3000)) {
                Ok(listener) => sockets.push(listener),
                Err(e)
                    if ip.is_ipv6()
                        && (e.kind() == std::io::ErrorKind::AddrNotAvailable
                            || matches!(e.raw_os_error(), Some(10047 | 97))) =>
                {
                    ()
                }
                Err(_) => return Err(Failure::Busy),
            }
        }
        Ok(Self { request, sockets })
    }

    pub(crate) fn url(&self) -> String {
        self.request.url()
    }

    pub(crate) fn finish(self, stop: &AtomicBool) -> Result<TokenInfo> {
        let code = receive(self.sockets, &self.request.state, stop, WAIT)?;
        if stop.load(Ordering::Acquire) {
            return Err(Failure::Cancelled);
        }
        let pair = provider::exchange(&self.request.exchange_form(&code), None)?;
        if stop.load(Ordering::Acquire) {
            provider::revoke(&pair.token);
            return Err(Failure::Cancelled);
        }
        Ok(pair)
    }
}

pub(super) enum Callback {
    Ignore,
    Denied,
    Code(String),
}

pub(super) fn callback(raw: &str, state: &str) -> Callback {
    let mut lines = raw.split("\r\n");
    let mut first = lines.next().unwrap_or("").split_ascii_whitespace();
    let (Some("GET"), Some(path), Some("HTTP/1.1" | "HTTP/1.0"), None) =
        (first.next(), first.next(), first.next(), first.next())
    else {
        return Callback::Ignore;
    };
    let Some(query) = path.strip_prefix("/?") else {
        return Callback::Ignore;
    };
    let mut hosts = lines
        .filter_map(|h| h.split_once(':'))
        .filter(|(k, _)| k.eq_ignore_ascii_case("host"));
    if !hosts
        .next()
        .is_some_and(|(_, v)| v.trim().eq_ignore_ascii_case("localhost:3000"))
        || hosts.next().is_some()
    {
        return Callback::Ignore;
    }
    let (mut seen_state, mut code, mut error) = (false, None, false);
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "state" if !seen_state && value == state => seen_state = true,
            "code"
                if code.is_none()
                    && !value.is_empty()
                    && value.len() <= 4096
                    && value.bytes().all(|c| c.is_ascii_graphic()) =>
            {
                code = Some(value.into_owned())
            }
            "error" if !error => error = true,
            "code" | "error" | "state" => return Callback::Ignore,
            _ => (),
        }
    }
    match (seen_state, code, error) {
        (true, Some(value), false) => Callback::Code(value),
        (true, None, true) => Callback::Denied,
        _ => Callback::Ignore,
    }
}

fn read_request(stream: &mut TcpStream, state: &str, stop: &AtomicBool) -> Callback {
    let _ = stream.set_nonblocking(false);
    if stream
        .set_read_timeout(Some(Duration::from_millis(350)))
        .is_err()
    {
        return Callback::Ignore;
    }
    let mut data = [0u8; MAX_HEADERS];
    let mut used = 0;
    let start = Instant::now();
    while used < data.len()
        && start.elapsed() < Duration::from_secs(1)
        && !stop.load(Ordering::Acquire)
    {
        let Ok(n) = stream.read(&mut data[used..]) else {
            break;
        };
        if n == 0 {
            break;
        }
        used += n;
        if let Some(end) = data[..used].windows(4).position(|v| v == b"\r\n\r\n") {
            return callback(std::str::from_utf8(&data[..end]).unwrap_or_default(), state);
        }
    }
    Callback::Ignore
}

pub(super) fn receive(
    sockets: Vec<TcpListener>,
    state: &str,
    stop: &AtomicBool,
    wait: Duration,
) -> Result<String> {
    for s in &sockets {
        s.set_nonblocking(true).map_err(|_| Failure::Unavailable)?;
    }
    let start = Instant::now();
    while start.elapsed() < wait {
        if stop.load(Ordering::Acquire) {
            return Err(Failure::Cancelled);
        }
        for socket in &sockets {
            let (mut stream, peer) = match socket.accept() {
                Ok(pair) => pair,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                Err(_) => return Err(Failure::Unavailable),
            };
            if !peer.ip().is_loopback() {
                continue;
            }
            let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
            let received = read_request(&mut stream, state, stop);
            if stop.load(Ordering::Acquire) {
                return Err(Failure::Cancelled);
            }
            if start.elapsed() >= wait {
                return Err(Failure::Timeout);
            }
            if matches!(received, Callback::Ignore) {
                let _=stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n");
                continue;
            }
            let _ = stream.write_all(return_page(matches!(received, Callback::Code(_))).as_bytes());
            return match received {
                Callback::Code(code) => Ok(code),
                _ => Err(Failure::Denied),
            };
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    Err(Failure::Timeout)
}

// No account, authorization code, third-party assets or links on the return page.
// Approval is separate from saving the connection, which can still fail locally.
pub(super) fn return_page(ok: bool) -> String {
    let (lang, title, detail) = match (crate::i18n::english(), ok) {
        (false, true) => (
            "ru",
            "Разрешение получено",
            "Вернись в FastClipper, чтобы проверить подключение. Эту вкладку можно закрыть.",
        ),
        (false, false) => (
            "ru",
            "Вход отменён",
            "Ты можешь закрыть вкладку и вернуться в FastClipper.",
        ),
        (true, true) => (
            "en",
            "Permission granted",
            "Return to FastClipper to check your connection. You can close this tab.",
        ),
        (true, false) => (
            "en",
            "Sign-in cancelled",
            "You can close this tab and return to FastClipper.",
        ),
    };
    let body = format!(
        r#"<!doctype html><html lang="{lang}"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{title} · FastClipper</title>
<link rel="icon" href="data:,"><style>
*{{box-sizing:border-box}}body{{margin:0;background:#19191d;color:#f6f5f9;font:16px/1.5 "Segoe UI",sans-serif;min-height:100vh;display:grid;place-items:center;padding:24px}}
main{{max-width:28em}}header{{display:flex;align-items:center;gap:12px;font-weight:650;font-size:20px}}i{{display:flex;justify-content:center;align-items:center;height:36px;width:36px;background:#9046ff;border-radius:11px;gap:4px}}i:before,i:after{{content:"";height:14px;width:4px;border-radius:3px;background:white}}
h1{{font-size:clamp(23px,5vw,32px);line-height:1.2;margin:32px 0 12px}}p{{color:#c3c0cd;margin:0}}
</style><main><header><i></i>FastClipper</header><h1>{title}</h1><p>{detail}</p></main></html>"#
    );
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; frame-ancestors 'none'\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}
