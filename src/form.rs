//! Small GET forms used by server-rendered search pages.
use crate::{MAX_URL, web_url};
use html5gum::StartTag;
use url::Url;

pub(crate) fn attr<'a>(tag: &'a StartTag<()>, name: &[u8]) -> &'a str {
    tag.attributes
        .get(name)
        .and_then(|v| std::str::from_utf8(&v.value).ok())
        .unwrap_or("")
}

#[derive(Debug)]
pub struct SearchForm {
    action: Url,
    field: String,
    hidden: Vec<(String, String)>,
    pub initial: String,
    pub label: String,
}

impl SearchForm {
    pub(crate) fn new(tag: &StartTag<()>, base: &Url, location: &Url) -> Option<Self> {
        let method = attr(tag, b"method");
        if !method.is_empty() && !method.eq_ignore_ascii_case("get") {
            return None;
        }
        let action = attr(tag, b"action");
        let url = if action.is_empty() {
            location.clone()
        } else {
            base.join(action).ok()?
        };
        Some(Self {
            action: web_url(url).ok()?,
            field: String::new(),
            hidden: vec![],
            initial: String::new(),
            label: String::new(),
        })
    }

    pub(crate) fn control(&mut self, tag: &StartTag<()>) -> bool {
        if tag.attributes.contains_key(&b"disabled"[..]) {
            return true;
        }
        let name = attr(tag, b"name");
        if name.is_empty() {
            return true;
        }
        let value = attr(tag, b"value");
        if name.len() > 256 || value.len() > MAX_URL {
            return false;
        }
        match attr(tag, b"type").to_ascii_lowercase().as_str() {
            "hidden" if self.hidden.len() < 32 => self.hidden.push((name.into(), value.into())),
            "" | "text" | "search" if self.field.is_empty() => {
                self.field = name.into();
                self.initial = value.into();
                self.label = [
                    attr(tag, b"placeholder"),
                    attr(tag, b"aria-label"),
                    "Поиск на странице",
                ]
                .into_iter()
                .find(|s| !s.is_empty())
                .unwrap()
                .chars()
                .take(120)
                .collect();
            }
            "submit" | "button" => {}
            _ => return false,
        }
        true
    }

    pub(crate) fn usable(&self) -> bool {
        !self.field.is_empty()
    }

    pub fn submit(&self, query: &str) -> Result<Url, String> {
        let mut url = self.action.clone();
        url.set_query(None);
        url.query_pairs_mut()
            .extend_pairs(&self.hidden)
            .append_pair(&self.field, query);
        web_url(url)
    }
}
