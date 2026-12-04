//! Portable reading engine. Platform adapters present a Document and navigate its links.
pub mod adblock;
pub mod document;
pub mod form;
pub mod history;
pub mod javascript;
pub mod network;
pub mod settings;

use url::Url;

pub const MAX_URL: usize = 4096;

pub fn web_url(url: Url) -> Result<Url, String> {
    if !matches!(url.scheme(), "https" | "http") || url.host().is_none() {
        return Err("Поддерживаются только адреса HTTP и HTTPS".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Адреса со встроенными учётными данными не поддерживаются".into());
    }
    if url.as_str().len() > MAX_URL {
        return Err("Адрес слишком длинный".into());
    }
    Ok(url)
}

pub fn address(input: &str) -> Result<Url, String> {
    let input = input.trim();
    if input.is_empty() || input.len() > MAX_URL || input.chars().any(char::is_whitespace) {
        return Err("Введите адрес сайта".into());
    }
    let parsed = if input.contains("://") {
        Url::parse(input)
    } else {
        Url::parse(&format!("https://{input}"))
    };
    web_url(parsed.map_err(|_| "Проверьте адрес сайта")?)
}

#[cfg(windows)]
pub mod chrome;
