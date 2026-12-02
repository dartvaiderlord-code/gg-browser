use crate::{MAX_URL, web_url};
use html5gum::{DefaultEmitter, Token, Tokenizer};
use url::Url;

pub const MAX_TEXT: usize = 512 * 1024;
pub const MAX_SPANS: usize = 1024;

#[derive(Debug, PartialEq)]
pub enum Style {
    Heading,
    Subheading,
    Link(Url),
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
    pub title: String,
    pub text: String,
    pub spans: Vec<Span>,
    pub truncated: bool,
}

#[derive(Default)]
struct Writer {
    doc: Document,
    units: i32,
    pending_space: bool,
    breaks: usize,
}

impl Writer {
    fn push(&mut self, c: char) -> bool {
        if self.doc.text.len() + c.len_utf8() > MAX_TEXT {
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

pub fn html(text: &str, location: &Url) -> Document {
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
    let mut header = None;

    for token in Tokenizer::new_with_emitter(text, emitter).flatten() {
        match token {
            Token::StartTag(tag) if hidden.is_none() => {
                let name = tag.name.as_slice();
                match name {
                    b"svg" if tag.self_closing => {}
                    b"script" | b"style" | b"template" | b"svg" | b"iframe" => {
                        hidden_depth = 1;
                        hidden = Some(tag.name)
                    }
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
                            w.flush_space();
                            link = target.map(|url| (w.units, Style::Link(url)));
                        }
                    }
                    _ if in_head => {}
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
                match name {
                    b"head" => in_head = false,
                    b"title" => in_title = false,
                    b"pre" => {
                        preformatted = false;
                        w.separate(2);
                    }
                    b"a" => w.finish_span(link.take()),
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
        if w.doc.truncated {
            break;
        }
    }
    w.finish_span(link);
    w.finish_span(header);
    w.doc
}
