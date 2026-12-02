use crate::{
    document::{self, Document},
    web_url,
};
use encoding_rs::{Encoding, UTF_8};
use std::time::Duration;
use ureq::{
    Agent, ResponseExt,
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
        .user_agent("GG-Browser/0.1")
        .build()
        .into()
}

pub struct Page {
    pub location: Url,
    pub document: Document,
    pub bytes: usize,
}

pub fn fetch(client: &Agent, url: Url) -> Result<Page, String> {
    let url = web_url(url)?;
    let mut response = client
        .get(url.as_str())
        .header("Accept", "text/html, text/plain")
        .call()
        .map_err(|e| format!("Ошибка запроса: {e}"))?;
    let location = web_url(
        Url::parse(&response.get_uri().to_string()).map_err(|_| "Некорректный адрес ответа")?,
    )?;
    let body = response.body_mut();
    let mime = body.mime_type().unwrap_or("text/html");
    let is_html = mime.eq_ignore_ascii_case("text/html")
        || mime.eq_ignore_ascii_case("application/xhtml+xml");
    if !is_html && !mime.eq_ignore_ascii_case("text/plain") {
        return Err(format!("Тип документа {mime} пока не поддерживается"));
    }
    let encoding = body
        .charset()
        .and_then(|s| Encoding::for_label(s.trim_matches('"').as_bytes()))
        .unwrap_or(UTF_8);
    let bytes = body
        .with_config()
        .limit(MAX_BODY)
        .read_to_vec()
        .map_err(|e| format!("Ошибка чтения (предел 2 МиБ): {e}"))?;
    let (decoded, _, _) = encoding.decode(&bytes);
    let document = if is_html {
        document::html(&decoded, &location)
    } else {
        document::plain(&decoded)
    };
    Ok(Page {
        location,
        document,
        bytes: bytes.len(),
    })
}
