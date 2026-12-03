//! Minimal Windows SDK Rich Edit bindings missing from windows-sys.
#![allow(unsafe_op_in_unsafe_fn)]
use super::{Palette, THEME, Theme, wide};
use gg_browser::document::{Document, Style};
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Gdi::InvalidateRect,
    UI::{
        Controls::{EM_SETSEL, NMHDR},
        WindowsAndMessaging::{SendMessageW, SetWindowTextW, WM_SETREDRAW, WM_USER},
    },
};

pub const EN_LINK: u32 = 0x070b;

// richedit.h uses #pragma pack(4) around ENLINK, with an already-defined NMHDR.
#[repr(C, packed(4))]
pub struct LinkNotice {
    pub header: NMHDR,
    pub message: u32,
    pub wparam: usize,
    pub lparam: isize,
    pub start: i32,
    pub end: i32,
}

#[repr(C)]
#[derive(Default)]
// CHARFORMAT2W layout from richedit.h.
struct CharFormat {
    size: u32,
    mask: u32,
    effects: u32,
    height: i32,
    offset: i32,
    color: u32,
    charset: u8,
    pitch: u8,
    face: [u16; 32],
    weight: u16,
    spacing: i16,
    background: u32,
    locale: u32,
    cookie: u32,
    style: i16,
    kerning: u16,
    underline_type: u8,
    animation: u8,
    author: u8,
    underline_color: u8,
}

pub unsafe fn init(hwnd: HWND) {
    SendMessageW(hwnd, WM_USER + 53, 0, 600_000); // EM_EXLIMITTEXT
    SendMessageW(hwnd, WM_USER + 69, 0, 0x04000000); // EM_SETEVENTMASK, ENM_LINK
}

pub unsafe fn select(hwnd: HWND, start: i32, end: i32) {
    SendMessageW(hwnd, EM_SETSEL, start as usize, end as isize);
}

pub unsafe fn render(hwnd: HWND, doc: &Document, p: Palette, points: i32, retain_scroll: bool) {
    let mut scroll = POINT::default();
    if retain_scroll {
        SendMessageW(hwnd, WM_USER + 221, 0, &mut scroll as *mut _ as isize);
    }
    SendMessageW(hwnd, WM_SETREDRAW, 0, 0);
    SendMessageW(hwnd, WM_USER + 67, 0, p.paper as isize);
    let content: Vec<u16> = doc
        .text
        .encode_utf16()
        .map(|c| if c == 10 { 13 } else { c })
        .chain([0])
        .collect();
    SetWindowTextW(hwnd, content.as_ptr());
    let mut fmt = CharFormat {
        size: size_of::<CharFormat>() as u32,
        mask: 0xe400_0027, // size, colors, face, link, underline and bold
        background: p.paper,
        color: p.ink,
        height: 20 * points,
        ..Default::default()
    };
    let face = wide("Segoe UI");
    fmt.face[..face.len()].copy_from_slice(&face);
    select(hwnd, 0, -1);
    SendMessageW(hwnd, WM_USER + 68, 1, &fmt as *const _ as isize);
    // Apply headings first so nested links retain their color and click behavior.
    for span in &doc.spans {
        if matches!(span.style, Style::Bold | Style::Italic) {
            fmt.mask = if span.style == Style::Bold { 1 } else { 2 };
            fmt.effects = fmt.mask;
            select(hwnd, span.start, span.end);
            SendMessageW(hwnd, WM_USER + 68, 1, &fmt as *const _ as isize);
        } else if matches!(span.style, Style::Heading | Style::Subheading) {
            fmt.mask = 0x8000_0001;
            fmt.effects = 1;
            fmt.height = 20 * (points + if span.style == Style::Heading { 13 } else { 5 });
            select(hwnd, span.start, span.end);
            SendMessageW(hwnd, WM_USER + 68, 1, &fmt as *const _ as isize);
        }
    }
    // Some Rich Edit implementations force system blue on CFE_LINK runs.
    // Use a pale highlight in dark mode for contrast on both renderers.
    fmt.mask = 0x4400_0024;
    fmt.background = if THEME.get() != Theme::Light {
        p.accent
    } else {
        p.paper
    };
    fmt.color = p.link;
    fmt.effects = 0x24;
    for span in &doc.spans {
        if matches!(span.style, Style::Link(_) | Style::Action(..)) {
            select(hwnd, span.start, span.end);
            SendMessageW(hwnd, WM_USER + 68, 1, &fmt as *const _ as isize);
        }
    }
    select(hwnd, 0, 0);
    SendMessageW(hwnd, WM_USER + 222, 0, &scroll as *const _ as isize);
    SendMessageW(hwnd, WM_SETREDRAW, 1, 0);
    InvalidateRect(hwnd, null(), 1);
}
