use crate::{MAX_URL, web_url};
use html5gum::{DefaultEmitter, Token, Tokenizer};
use url::Url;

pub const MAX_TEXT: usize = 512 * 1024;
pub const MAX_SPANS: usize = 1024;

#[derive(Debug, PartialEq)]
pub enum Style {
    Heading,
    Subheading,
    Bold,
    Italic,
    Link(Url),
    Action(usize, Option<Url>),
}

#[derive(Debug)]
pub struct Span {
    // Windows Rich Edit uses UTF-16 character positions, with one unit per paragraph separator.
    pub start: i32,
    pub end: i32,
    pub style: Style,
}

#[derive(Debug, Default)]
pub struct Document {
    pub search: Option<crate::form::SearchForm>,
    pub title: String,
    pub text: String,
    pub spans: Vec<Span>,
    pub truncated: bool,
    pub has_scripts: bool,
}

#[derive(Default)]
struct Writer {
    doc: Document,
    units: i32,
    pending_space: bool,
    full: bool,
    breaks: usize,
}

impl Writer {
    fn push(&mut self, c: char) -> bool {
        if self.doc.text.len() + c.len_utf8() > MAX_TEXT {
            self.full = true;
            self.doc.truncated = true;
            return false;
        }
        self.doc.text.push(c);
        self.units += c.len_utf16() as i32;
        true
    }

    fn separate(&mut self, lines: usize) {
        self.breaks = self.breaks.max(lines);
        self.pending_space = false;
    }

    fn flush_space(&mut self) {
        if !self.doc.text.is_empty() {
            if self.breaks > 0 {
                for _ in 0..self.breaks {
                    self.push('\n');
                }
            } else if self.pending_space {
                self.push(' ');
            }
        }
        self.breaks = 0;
        self.pending_space = false;
    }

    fn words(&mut self, text: &str) {
        for c in text.chars() {
            if c.is_ascii_whitespace() {
                self.pending_space = true;
            } else if !c.is_control() {
                if self.pending_space || self.breaks != 0 {
                    self.flush_space();
                }
                if !self.push(c) {
                    break;
                }
            }
        }
    }

    fn finish_span(&mut self, span: Option<(i32, Style)>) {
        if let Some((start, style)) = span
            && self.units > start
        {
            if self.doc.spans.len() == MAX_SPANS {
                self.doc.truncated = true;
            } else {
                self.doc.spans.push(Span {
                    start,
                    end: self.units,
                    style,
                });
            }
        }
    }
}

pub fn plain(text: &str) -> Document {
    let mut w = Writer::default();
    let mut previous_cr = false;
    for c in text.chars() {
        let display = match c {
            '\r' => Some('\n'),
            '\n' if previous_cr => None,
            '\n' | '\t' => Some(c),
            _ if c.is_control() => None,
            _ => Some(c),
        };
        if let Some(ch) = display
            && !w.push(ch)
        {
            break;
        }
        previous_cr = c == '\r';
    }
    w.doc
}

fn heading(tag: &[u8]) -> bool {
    matches!(tag, b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6")
}

#[derive(Default)]
struct Inline {
    depth: usize,
    start: i32,
}
impl Inline {
    fn open(&mut self, w: &mut Writer) {
        if self.depth == 0 {
            w.flush_space();
            self.start = w.units;
        }
        self.depth += 1;
    }
    fn close(&mut self, w: &mut Writer, style: Style) {
        if self.depth > 0 {
            self.depth -= 1;
            if self.depth == 0 {
                w.finish_span(Some((self.start, style)));
            }
        }
    }
}
fn invisible(tag: &html5gum::StartTag<()>) -> bool {
    tag.attributes.contains_key(&b"hidden"[..])
        || crate::form::attr(tag, b"style").split(';').any(|rule| {
            let Some((key, val)) = rule.split_once(':') else {
                return false;
            };
            key.trim().eq_ignore_ascii_case("display")
                && val
                    .trim()
                    .trim_end_matches("!important")
                    .trim()
                    .eq_ignore_ascii_case("none")
        })
}
fn void_element(tag: &[u8]) -> bool {
    matches!(
        tag,
        b"br"
            | b"hr"
            | b"input"
            | b"area"
            | b"base"
            | b"col"
            | b"embed"
            | b"img"
            | b"link"
            | b"meta"
            | b"param"
            | b"source"
            | b"track"
            | b"wbr"
    )
}

pub fn html(text: &str, location: &Url) -> Document {
    parse_html(text, location, false)
}
pub(crate) fn scripted_html(text: &str, location: &Url) -> Document {
    parse_html(text, location, true)
}
fn parse_html(text: &str, location: &Url, scripted: bool) -> Document {
    let mut emitter = DefaultEmitter::<()>::default();
    emitter.naively_switch_states(true);
    let mut w = Writer::default();
    let mut base = None;
    let mut in_head = false;
    let mut in_title = false;
    let mut hidden = None;
    let mut hidden_depth = 0;
    let mut preformatted = false;
    let mut link = None;
    let mut actions = Vec::new();
    let mut header = None;

    let mut bold = Inline::default();
    let mut italic = Inline::default();
    let mut form = None;
    let mut after_link = false;
    let mut tokens = Tokenizer::new_with_emitter(text, emitter);
    while let Some(Ok(token)) = tokens.next() {
        match token {
            Token::StartTag(tag) if hidden.is_none() => {
                let name = tag.name.as_slice();
                if name == b"script"
                    || tag.attributes.contains_key(&b"onclick"[..])
                    || (name == b"body" && tag.attributes.contains_key(&b"onload"[..]))
                {
                    w.doc.has_scripts = true;
                }
                let control = matches!(name, b"input" | b"textarea") && form.is_some();
                if !control && !tag.attributes.is_empty() && invisible(&tag) {
                    if !(void_element(name) || name == b"svg" && tag.self_closing) {
                        hidden_depth = 1;
                        hidden = Some(tag.name);
                    }
                    continue;
                }
                if scripted
                    && !void_element(name)
                    && let Ok(index) = crate::form::attr(&tag, b"data-gg-click").parse::<usize>()
                {
                    w.flush_space();
                    let url = if name == b"a" && tag.attributes.contains_key(&b"href"[..]) {
                        base.as_ref()
                            .unwrap_or(location)
                            .join(crate::form::attr(&tag, b"href"))
                            .ok()
                            .and_then(|u| web_url(u).ok())
                    } else {
                        None
                    };
                    actions.push((tag.name.clone(), w.units, Style::Action(index, url), 0usize));
                } else if let Some((active, _, _, depth)) = actions.last_mut()
                    && active.as_slice() == name
                {
                    *depth += 1;
                }
                match name {
                    b"svg" if tag.self_closing => {}
                    b"script" | b"style" | b"template" | b"svg" | b"iframe" => {
                        hidden_depth = 1;
                        hidden = Some(tag.name)
                    }
                    b"noscript" => tokens.set_state(html5gum::State::Data),
                    b"form" if w.doc.search.is_none() => {
                        form = crate::form::SearchForm::new(
                            &tag,
                            base.as_ref().unwrap_or(location),
                            location,
                        )
                    }
                    b"input" | b"textarea" if form.is_some() => {
                        if !form.as_mut().unwrap().control(&tag) {
                            form = None;
                        }
                    }
                    b"select" if form.is_some() => form = None,
                    b"head" => in_head = true,
                    b"body" => in_head = false,
                    b"title" => in_title = true,
                    b"base" | b"a" => {
                        let target = tag
                            .attributes
                            .get(&b"href"[..])
                            .and_then(|v| std::str::from_utf8(&v.value).ok())
                            .filter(|v| v.len() <= MAX_URL)
                            .and_then(|v| base.as_ref().unwrap_or(location).join(v).ok())
                            .and_then(|url| web_url(url).ok());
                        if name == b"base" {
                            if base.is_none() {
                                base = target;
                            }
                        } else if !in_head {
                            w.finish_span(link.take());
                            if after_link {
                                w.pending_space = true;
                            }
                            w.flush_space();
                            if !scripted || !tag.attributes.contains_key(&b"data-gg-click"[..]) {
                                link = target.map(|url| (w.units, Style::Link(url)));
                            }
                        }
                    }
                    _ if in_head => {}
                    b"strong" | b"b" => bold.open(&mut w),
                    b"em" | b"i" => italic.open(&mut w),
                    _ if heading(name) => {
                        w.finish_span(header.take());
                        w.separate(2);
                        w.flush_space();
                        header = Some((
                            w.units,
                            if name == b"h1" {
                                Style::Heading
                            } else {
                                Style::Subheading
                            },
                        ));
                    }
                    b"pre" => {
                        preformatted = true;
                        w.separate(2);
                    }
                    b"img" => {
                        if let Some(alt) = tag.attributes.get(&b"alt"[..]) {
                            w.words(&String::from_utf8_lossy(&alt.value));
                        }
                    }
                    b"br" | b"tr" | b"div" => w.separate(1),
                    b"li" => {
                        w.separate(1);
                        w.words("• ");
                    }
                    b"p" | b"section" | b"article" | b"blockquote" => w.separate(2),
                    b"td" | b"th" => w.pending_space = true,
                    _ => {}
                }
            }
            Token::StartTag(tag)
                if hidden.as_ref() == Some(&tag.name)
                    && !(tag.name == b"svg" && tag.self_closing) =>
            {
                hidden_depth += 1;
            }
            Token::EndTag(tag) => {
                let name = tag.name.as_slice();
                if let Some(skip) = &hidden {
                    if skip.as_slice() == name {
                        hidden_depth -= 1;
                        if hidden_depth == 0 {
                            hidden = None;
                        }
                    }
                    continue;
                }
                if let Some((active, _, _, depth)) = actions.last_mut()
                    && active.as_slice() == name
                {
                    if *depth == 0 {
                        let (_, start, style, _) = actions.pop().unwrap();
                        w.finish_span(Some((start, style)));
                    } else {
                        *depth -= 1;
                    }
                }
                match name {
                    b"head" => in_head = false,
                    b"title" => in_title = false,
                    b"strong" | b"b" => bold.close(&mut w, Style::Bold),
                    b"em" | b"i" => italic.close(&mut w, Style::Italic),
                    b"pre" => {
                        preformatted = false;
                        w.separate(2);
                    }
                    b"a" => {
                        w.finish_span(link.take());
                        after_link = true;
                    }
                    b"form" if w.doc.search.is_none() => {
                        w.doc.search = form.take().filter(|f| f.usable())
                    }
                    _ if heading(name) => {
                        w.finish_span(header.take());
                        w.separate(2);
                    }
                    b"p" | b"blockquote" => w.separate(2),
                    b"div" | b"tr" | b"li" => w.separate(1),
                    _ => {}
                }
            }
            Token::String(value) if hidden.is_none() => {
                after_link = false;
                let s = String::from_utf8_lossy(&value.value);
                if in_title {
                    let remaining = 256usize.saturating_sub(w.doc.title.chars().count());
                    w.doc
                        .title
                        .extend(s.chars().filter(|c| !c.is_control()).take(remaining));
                } else if !in_head && preformatted {
                    w.flush_space();
                    for c in s
                        .chars()
                        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                    {
                        if !w.push(c) {
                            break;
                        }
                    }
                } else if !in_head {
                    w.words(&s);
                }
            }
            _ => {}
        }
        if w.full {
            break;
        }
    }
    if w.doc.search.is_none() {
        w.doc.search = form.filter(|f| f.usable());
    }
    w.finish_span(link);
    w.finish_span(header);
    w.doc
}
