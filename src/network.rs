use crate::{
    document::{self, Document},
    web_url,
};
use encoding_rs::{Encoding, UTF_8};
use std::time::Duration;
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig, TlsProvider},
};
use url::Url;

pub const MAX_BODY: u64 = 2 * 1024 * 1024;

pub fn agent() -> Agent {
    Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(Duration::from_secs(15)))
        .max_idle_connections(2)
        .max_redirects(5)
        .user_agent(concat!("GG-Browser/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

pub struct Page {
    pub scripts: String,
    pub session: Option<crate::javascript::Session>,
    pub location: Url,
    pub document: Document,
    pub bytes: usize,
}

pub fn fetch(client: &Agent, url: Url) -> Result<Page, String> {
    let source = fetch_source(client, url, |_, _| Ok(()))?;
    let bytes = source.bytes;
    let mut document = source.render();
    let mut session = None;
    let mut scripts = String::new();
    if source.is_html && document.has_scripts {
        if source.csp {
            scripts = "JS заблокирован политикой страницы".into();
        } else {
            match crate::javascript::Session::start(&source) {
                Ok((worker, snapshot)) => {
                    if snapshot.executed > 0 || snapshot.live {
                        document = snapshot.document(&source.location);
                    }
                    scripts = snapshot.status();
                    session = worker;
                }
                Err(e) => scripts = format!("JS: {e}"),
            }
        }
    }
    Ok(Page {
        location: source.location,
        document,
        bytes,
        session,
        scripts,
    })
}

/// Decoded source is available to a future editor; normal navigation drops it after layout.
pub struct Source {
    pub csp: bool,
    pub location: Url,
    pub text: String,
    pub is_html: bool,
    pub bytes: usize,
}
impl Source {
    pub fn render(&self) -> Document {
        if self.is_html {
            document::html(&self.text, &self.location)
        } else {
            document::plain(&self.text)
        }
    }
}

/// Build fresh application headers on every hop, including redirects. A policy can
/// reject the destination or change those headers before anything goes on the wire.
pub fn fetch_source(
    client: &Agent,
    url: Url,
    mut policy: impl FnMut(&Url, &mut ureq::http::HeaderMap) -> Result<(), String>,
) -> Result<Source, String> {
    load_resource(client, url, false, &mut policy)
}

pub(crate) fn load_resource(
    client: &Agent,
    url: Url,
    script: bool,
    mut policy: impl FnMut(&Url, &mut ureq::http::HeaderMap) -> Result<(), String>,
) -> Result<Source, String> {
    let accept = if script {
        "text/javascript, application/javascript"
    } else {
        "text/html, text/plain"
    };
    let (location, mut response) = get(client, url, accept, &mut policy)?;
    if response.status().as_u16() >= 400 {
        return Err(format!("Ошибка HTTP {}", response.status()));
    }
    let csp = response.headers().contains_key("content-security-policy");
    let body = response.body_mut();
    let mime = body.mime_type().unwrap_or("text/html");
    let is_html = mime.eq_ignore_ascii_case("text/html")
        || mime.eq_ignore_ascii_case("application/xhtml+xml");
    let allowed = if script {
        crate::javascript::javascript_mime(mime)
    } else {
        is_html || mime.eq_ignore_ascii_case("text/plain")
    };
    if !allowed {
        return Err(format!("Тип документа {mime} пока не поддерживается"));
    }
    let encoding = body
        .charset()
        .and_then(|s| Encoding::for_label(s.trim_matches('"').as_bytes()));
    let bytes = body
        .with_config()
        .limit(MAX_BODY)
        .read_to_vec()
        .map_err(|e| format!("Ошибка чтения (предел 2 МиБ): {e}"))?;
    let encoding = encoding
        .or_else(|| is_html.then(|| meta_encoding(&bytes)).flatten())
        .unwrap_or(UTF_8);
    let (decoded, _, _) = encoding.decode(&bytes);
    Ok(Source {
        csp,
        location,
        text: decoded.into_owned(),
        is_html,
        bytes: bytes.len(),
    })
}

fn meta_encoding(bytes: &[u8]) -> Option<&'static Encoding> {
    use html5gum::{Token, Tokenizer};
    for token in Tokenizer::new(&bytes[..bytes.len().min(1024)]).flatten() {
        if let Token::StartTag(tag) = token
            && tag.name == b"meta"
            && let Some(enc) = Encoding::for_label(crate::form::attr(&tag, b"charset").as_bytes())
        {
            return Some(enc);
        }
    }
    None
}

pub(crate) fn get(
    client: &Agent,
    url: Url,
    accept: &str,
    mut policy: impl FnMut(&Url, &mut ureq::http::HeaderMap) -> Result<(), String>,
) -> Result<(Url, ureq::http::Response<ureq::Body>), String> {
    let mut location = web_url(url)?;
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    let mut redirects = 0;
    let response = loop {
        if crate::adblock::blocked(&location) {
            return Err("Запрос заблокирован фильтром рекламы".into());
        }
        let remaining = deadline
            .checked_duration_since(std::time::Instant::now())
            .ok_or("Время запроса истекло")?;
        let mut req = client
            .get(location.as_str())
            .header("Accept", accept)
            .config()
            .timeout_global(Some(remaining))
            .http_status_as_error(false)
            .max_redirects(0)
            .build();
        policy(&location, req.headers_mut().ok_or("Некорректный запрос")?)?;
        let res = req.call().map_err(|e| format!("Ошибка запроса: {e}"))?;
        if !matches!(res.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            break res;
        }
        if redirects == 5 {
            return Err("Слишком много перенаправлений".into());
        }
        let next = res
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .ok_or("Не указан адрес перенаправления")?;
        location = web_url(
            location
                .join(next)
                .map_err(|_| "Некорректное перенаправление")?,
        )?;
        redirects += 1;
    };
    Ok((location, response))
}
