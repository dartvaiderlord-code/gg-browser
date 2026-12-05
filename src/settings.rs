//! Saved preferences and address-bar interpretation.
use crate::{MAX_URL, address};
use serde::{Deserialize, Serialize};
use std::path::Path;
use url::Url;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Home {
    #[default]
    Dial,
    Blank,
    Site,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Search {
    #[default]
    Google,
    Yandex,
    DuckDuckGo,
    Bing,
}
impl Search {
    pub const ALL: [Self; 4] = [Self::Google, Self::Yandex, Self::DuckDuckGo, Self::Bing];
    pub fn name(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::Yandex => "Яндекс",
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Bing => "Bing",
        }
    }
    pub fn resolve(self, input: &str) -> Result<Url, String> {
        let input = input.trim();
        if input.is_empty() || input.len() > MAX_URL || input.chars().any(char::is_control) {
            return Err("Введите адрес или поисковый запрос".into());
        }
        let host = input.split(['/', '?', '#']).next().unwrap_or("");
        let first = host.split(':').next().unwrap_or("");
        if let Some((scheme, tail)) = input.split_once(':') {
            let valid_scheme = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.'));
            let port = tail
                .split(['/', '?', '#'])
                .next()
                .and_then(|p| p.parse::<u16>().ok());
            if valid_scheme && port.is_none() && !input.contains(char::is_whitespace) {
                return crate::web_url(Url::parse(input).map_err(|_| "Проверьте адрес сайта")?);
            }
        }
        let domain = !input.contains(char::is_whitespace)
            && (host.contains('.')
                || host.starts_with('[')
                || first.eq_ignore_ascii_case("localhost")
                || input.contains('/')
                || host
                    .split_once(':')
                    .is_some_and(|(_, p)| p.parse::<u16>().is_ok()));
        if domain {
            return address(input);
        }
        let (base, key) = match self {
            Self::Google => ("https://www.google.com/search", "q"),
            Self::Yandex => ("https://ya.ru/search/", "text"),
            Self::DuckDuckGo => ("https://duckduckgo.com/", "q"),
            Self::Bing => ("https://www.bing.com/search", "q"),
        };
        let mut u = Url::parse(base).unwrap();
        u.query_pairs_mut().append_pair(key, input);
        crate::web_url(u)
    }
}
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shortcut {
    pub name: String,
    pub url: String,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub home: Home,
    pub site: String,
    pub search: Search,
    pub block_ads: bool,
    pub suspend_tabs: bool,
    #[serde(deserialize_with = "read_shortcuts")]
    pub shortcuts: [Shortcut; 5],
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            home: Home::Dial,
            site: String::new(),
            search: Search::Google,
            block_ads: true,
            suspend_tabs: true,
            shortcuts: shortcuts([
                ("Яндекс", "https://ya.ru/"),
                ("Google", "https://www.google.com/"),
                ("YouTube", "https://www.youtube.com/"),
                ("Steam", "https://store.steampowered.com/"),
                ("Google Диск", "https://drive.google.com/"),
            ]),
        }
    }
}
fn shortcuts<const N: usize>(links: [(&str, &str); N]) -> [Shortcut; N] {
    links.map(|(name, url)| Shortcut {
        name: name.into(),
        url: url.into(),
    })
}

fn read_shortcuts<'de, D: serde::Deserializer<'de>>(input: D) -> Result<[Shortcut; 5], D::Error> {
    let mut links = Vec::<Shortcut>::deserialize(input)?;
    if links
        == shortcuts([
            ("Википедия", "https://ru.wikipedia.org/"),
            ("YouTube", "https://www.youtube.com/"),
            ("Яндекс", "https://ya.ru/"),
            ("GitHub", "https://github.com/"),
        ])
    {
        return Ok(Settings::default().shortcuts);
    }
    if links.len() == 4 {
        links.push(Shortcut::default());
    }
    links.try_into().map_err(|links: Vec<_>| {
        serde::de::Error::invalid_length(links.len(), &"four or five shortcuts")
    })
}

impl Settings {
    pub fn start_url(&self) -> Option<&str> {
        (self.home == Home::Site).then_some(self.site.as_str())
    }
    pub fn validate(&mut self) -> Result<(), String> {
        if self.home == Home::Site {
            self.site = address(&self.site)
                .map_err(|_| "Проверьте адрес начальной страницы")?
                .into();
        }
        for (i, s) in self.shortcuts.iter_mut().enumerate() {
            s.name = s.name.trim().to_owned();
            s.url = s.url.trim().to_owned();
            if s.name.is_empty() && s.url.is_empty() {
                continue;
            }
            if s.name.is_empty() || s.name.chars().count() > 40 {
                return Err(format!(
                    "Введите название сайта в строке {} (до 40 символов)",
                    i + 1
                ));
            }
            s.url = address(&s.url)
                .map_err(|_| format!("Проверьте адрес сайта в строке {}", i + 1))?
                .into();
        }
        Ok(())
    }
    pub fn read(path: &Path) -> Self {
        let read = || -> Option<Self> {
            if std::fs::metadata(path).ok()?.len() > 65536 {
                return None;
            }
            let mut s: Self = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
            s.validate().ok()?;
            Some(s)
        };
        read().unwrap_or_default()
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, path)
    }
}
