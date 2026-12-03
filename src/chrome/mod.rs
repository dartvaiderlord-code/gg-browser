//! Native window controls shared by both Windows engines. HWNDs belong to the UI thread.
#![allow(unsafe_op_in_unsafe_fn, clippy::missing_safety_doc)]
mod mode;
mod pirate;
pub use mode::*;
use std::{
    cell::Cell,
    ffi::c_void,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::*,
        UI::{
            Controls::*, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*,
        },
    },
    core::w,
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

pub const BRAND: usize = 1;
pub const BACK: usize = 2;
pub const FORWARD: usize = 3;
pub const RELOAD: usize = 4;
pub const GO: usize = 5;
pub const MENU: usize = 6;
pub const DARK: usize = 10;
pub const LARGER: usize = 11;
pub const SMALLER: usize = 12;
pub const RESET: usize = 13;
pub const PIRATE: usize = 14;
pub const LIGHT: usize = 15;
pub const NEW_TAB: usize = 16;
pub const CLOSE_TAB: usize = 17;
pub const SEARCH: usize = 18;
pub const SWITCH: u32 = WM_APP + 5;
pub const BACKGROUND: u32 = WM_APP + 6;
pub const CONTEXT: u32 = WM_APP + 7;
pub const TABS_ID: usize = 19;
pub const JS_RESULT: u32 = WM_APP + 8;
pub const BANNER: usize = 21;
const HOME_LABEL: usize = 25;
pub const QUERY_ID: usize = 20;
pub const ACTION: u32 = WM_APP + 1;
pub const LINK: u32 = WM_APP + 2;
pub const LAYOUT: u32 = WM_APP + 3;
pub const LOADED: u32 = WM_APP + 4;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | g << 8 | b << 16
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub rail: u32,
    pub paper: u32,
    pub ink: u32,
    pub muted: u32,
    pub accent: u32,
    pub link: u32,
}
thread_local! { pub static THEME: Cell<Theme> = const { Cell::new(Theme::Pirate) }; }
#[derive(Clone, Copy, PartialEq)]
pub enum Theme {
    Pirate,
    Dark,
    Light,
}
impl Palette {
    pub fn current() -> Self {
        if THEME.get() == Theme::Pirate {
            Self {
                rail: rgb(36, 29, 23),
                paper: rgb(25, 21, 18),
                ink: rgb(247, 225, 192),
                muted: rgb(208, 188, 155),
                accent: rgb(231, 181, 93),
                link: rgb(62, 40, 14),
            }
        } else if THEME.get() == Theme::Dark {
            Self {
                rail: rgb(31, 38, 39),
                paper: rgb(22, 28, 29),
                ink: rgb(229, 236, 229),
                muted: rgb(153, 172, 168),
                accent: rgb(155, 223, 180),
                link: rgb(13, 58, 49),
            }
        } else {
            Self {
                rail: rgb(232, 237, 231),
                paper: rgb(252, 253, 248),
                ink: rgb(29, 48, 44),
                muted: rgb(85, 105, 95),
                accent: rgb(174, 229, 190),
                link: rgb(15, 103, 76),
            }
        }
    }
}

fn preference_file() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("GG Browser")
            .join("appearance"),
    )
}
pub fn preferences() -> (Theme, i32) {
    let s = preference_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let mut fields = s.split_whitespace();
    (
        match fields.next() {
            Some("dark") => Theme::Dark,
            Some("light") => Theme::Light,
            _ => Theme::Pirate,
        },
        fields
            .next()
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(13)
            .clamp(9, 24),
    )
}
pub fn save_preferences(points: i32) -> std::io::Result<()> {
    let path = preference_file().ok_or_else(|| std::io::Error::other("LOCALAPPDATA"))?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(
        path,
        format!(
            "{} {points}\n",
            match THEME.get() {
                Theme::Dark => "dark",
                Theme::Light => "light",
                Theme::Pirate => "pirate",
            }
        ),
    )
}

pub unsafe fn title(hwnd: HWND, text: &str) {
    SetWindowTextW(hwnd, wide(text).as_ptr());
}
pub unsafe fn value(hwnd: HWND) -> String {
    let mut buf = vec![0; GetWindowTextLengthW(hwnd) as usize + 1];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..n as usize])
}
unsafe fn brush(dc: HDC, color: u32) -> HBRUSH {
    SetDCBrushColor(dc, color);
    GetStockObject(DC_BRUSH) as HBRUSH
}
unsafe fn draw_button(item: &DRAWITEMSTRUCT) {
    let p = Palette::current();
    let dc = item.hDC;
    let id = item.CtlID as usize;
    if id == BANNER {
        pirate::banner(item);
        return;
    }
    if id == TABS_ID {
        let mut buf = [0u16; 96];
        let mut tab = TCITEMW {
            mask: TCIF_TEXT,
            pszText: buf.as_mut_ptr(),
            cchTextMax: buf.len() as i32,
            ..Default::default()
        };
        SendMessageW(
            item.hwndItem,
            TCM_GETITEMW,
            item.itemID as usize,
            &mut tab as *mut _ as isize,
        );
        let selected = SendMessageW(item.hwndItem, TCM_GETCURSEL, 0, 0) == item.itemID as isize;
        let mut r = item.rcItem;
        FillRect(dc, &r, brush(dc, if selected { p.paper } else { p.rail }));
        let saved = SaveDC(dc);
        SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as _);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, if selected { p.ink } else { p.muted });
        InflateRect(&mut r, -6, 0);
        DrawTextW(
            dc,
            buf.as_ptr(),
            -1,
            &mut r,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        if selected {
            r.top = r.bottom - 2;
            FillRect(dc, &r, brush(dc, p.accent));
        }
        RestoreDC(dc, saved);
        return;
    }

    let brand = id == BRAND || id == SEARCH;
    let bg = if brand {
        p.accent
    } else if id == MODE_MENU || item.itemState & ODS_SELECTED != 0 {
        p.paper
    } else {
        p.rail
    };
    FillRect(dc, &item.rcItem, brush(dc, p.rail));
    let saved = SaveDC(dc);
    SelectObject(dc, brush(dc, bg));
    SelectObject(dc, GetStockObject(NULL_PEN));
    let mut rect = item.rcItem;
    RoundRect(dc, rect.left, rect.top, rect.right, rect.bottom, 12, 12);
    let font = SendMessageW(item.hwndItem, WM_GETFONT, 0, 0);
    SelectObject(dc, font as _);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(
        dc,
        if item.itemState & ODS_DISABLED != 0 {
            p.muted
        } else if brand {
            rgb(23, 55, 38)
        } else {
            p.ink
        },
    );
    if id == BRAND && THEME.get() == Theme::Pirate {
        let size = rect.bottom - rect.top - 6;
        pirate::flag(dc, (rect.right - size) / 2, 3, size);
    } else if matches!(id, RELOAD | GO) {
        let x = (rect.left + rect.right) / 2;
        let y = (rect.top + rect.bottom) / 2;
        let r = ((rect.bottom - rect.top) * 7 / 32).max(4);
        SelectObject(dc, GetStockObject(DC_PEN));
        SetDCPenColor(dc, p.ink);
        SelectObject(dc, GetStockObject(NULL_BRUSH));
        if id == RELOAD {
            Arc(
                dc,
                x - r,
                y - r,
                x + r + 1,
                y + r + 1,
                x + r,
                y - r,
                x + r,
                y,
            );
            MoveToEx(dc, x + r, y - r - 1, null_mut());
            LineTo(dc, x + r, y - r / 3);
            LineTo(dc, x + r / 3, y - r / 3);
        } else {
            MoveToEx(dc, x - r, y, null_mut());
            LineTo(dc, x + r, y);
            MoveToEx(dc, x, y - r, null_mut());
            LineTo(dc, x + r, y);
            LineTo(dc, x, y + r);
        }
    } else {
        let label = value(item.hwndItem);
        let text = wide(label.trim_end_matches(" ▾"));
        if id == MODE_MENU {
            let h = rect.bottom - rect.top;
            let x = rect.right - h / 2;
            let y = (rect.top + rect.bottom) / 2;
            SelectObject(dc, GetStockObject(DC_PEN));
            SetDCPenColor(dc, p.accent);
            MoveToEx(dc, x - 3, y - 1, null_mut());
            LineTo(dc, x, y + 2);
            LineTo(dc, x + 4, y - 2);
            rect.right -= h / 2;
        }
        DrawTextW(
            dc,
            text.as_ptr(),
            -1,
            &mut rect,
            DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX,
        );
    }
    if item.itemState & ODS_FOCUS != 0 {
        InflateRect(&mut rect, -3, -3);
        DrawFocusRect(dc, &rect);
    }
    RestoreDC(dc, saved);
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_COMMAND if lp != 0 && wp >> 16 == BN_CLICKED as usize => {
            PostMessageW(hwnd, ACTION, wp & 0xffff, 0);
            0
        }
        WM_SIZE | WM_MOVE => {
            PostMessageW(hwnd, LAYOUT, 0, 0);
            0
        }
        WM_GETMINMAXINFO => {
            let scale = GetDpiForWindow(hwnd).max(96) as i32;
            (*(lp as *mut MINMAXINFO)).ptMinTrackSize = POINT {
                x: 550 * scale / 96,
                y: 320 * scale / 96,
            };
            0
        }
        WM_DRAWITEM => {
            draw_button(&*(lp as *const DRAWITEMSTRUCT));
            1
        }
        WM_ERASEBKGND => {
            let dc = wp as HDC;
            let mut rect = RECT::default();
            GetClientRect(hwnd, &mut rect);
            let p = Palette::current();
            FillRect(dc, &rect, brush(dc, p.paper));
            let h = rect.bottom;
            let scale = GetDpiForWindow(hwnd).max(96) as i32;
            rect.bottom = 84 * scale / 96;
            FillRect(dc, &rect, brush(dc, p.rail));
            rect.top = h - 30 * scale / 96;
            rect.bottom = h;
            FillRect(dc, &rect, brush(dc, p.rail));
            let edit = GetDlgItem(hwnd, 7);
            if !edit.is_null() {
                let saved = SaveDC(dc);
                GetWindowRect(edit, &mut rect);
                MapWindowPoints(null_mut(), hwnd, &mut rect as *mut RECT as *mut POINT, 2);
                InflateRect(&mut rect, 5, 5);
                SelectObject(dc, brush(dc, p.paper));
                SelectObject(dc, GetStockObject(NULL_PEN));
                RoundRect(dc, rect.left, rect.top, rect.right, rect.bottom, 12, 12);
                RestoreDC(dc, saved);
            }
            1
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let dc = wp as HDC;
            let p = Palette::current();
            let bg = if msg == WM_CTLCOLOREDIT || GetDlgCtrlID(lp as HWND) == HOME_LABEL as i32 {
                p.paper
            } else {
                p.rail
            };
            SetBkColor(dc, bg);
            SetTextColor(
                dc,
                if msg == WM_CTLCOLOREDIT {
                    p.ink
                } else {
                    p.muted
                },
            );
            brush(dc, bg) as isize
        }
        WM_NOTIFY => {
            let header = &*(lp as *const NMHDR);
            if header.idFrom == TABS_ID && header.code == TCN_SELCHANGE {
                let index = SendMessageW(header.hwndFrom, TCM_GETCURSEL, 0, 0);
                PostMessageW(hwnd, SWITCH, index as usize, 0);
            }
            if header.code == EN_LINK {
                let notice = &*(lp as *const LinkNotice);
                if notice.message == WM_LBUTTONUP {
                    PostMessageW(hwnd, LINK, notice.start as usize, 0);
                    return 1;
                }
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub struct Controls {
    pub frame: HWND,
    pub mode: Mode,
    pub mode_button: HWND,
    home_label: HWND,
    pub edit: HWND,
    pub page: HWND,
    pub status: HWND,
    pub banner: HWND,
    pub tabs: HWND,
    pub plus: HWND,
    pub close: HWND,
    pub query: HWND,
    pub submit: HWND,
    pub buttons: [HWND; 6],
    pub font: HFONT,
    pub dpi: i32,
}

impl Controls {
    pub unsafe fn new(mode: Mode) -> Result<Self, String> {
        SetProcessDPIAware();
        let instance = GetModuleHandleW(null());
        if mode == Mode::Reader && LoadLibraryW(w!("Msftedit.dll")).is_null() {
            return Err("Не удалось загрузить Windows Rich Edit".into());
        }
        let class = if mode == Mode::Reader {
            w!("GGReaderWindow")
        } else {
            w!("GGWebWindow")
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let frame = CreateWindowExW(
            0,
            class,
            w!("GG Browser"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1040,
            720,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if frame.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let child = |class, label: &str, style, id: usize| {
            CreateWindowExW(
                0,
                class,
                wide(label).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                0,
                0,
                frame,
                id as *mut c_void,
                instance,
                null(),
            )
        };
        let init = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TAB_CLASSES,
        };
        InitCommonControlsEx(&init);
        let tabs = child(
            WC_TABCONTROLW,
            "",
            WS_TABSTOP | TCS_SINGLELINE | TCS_OWNERDRAWFIXED | TCS_FIXEDWIDTH,
            TABS_ID,
        );
        let plus = child(w!("BUTTON"), "+", WS_TABSTOP | BS_OWNERDRAW as u32, NEW_TAB);
        let close = child(
            w!("BUTTON"),
            "×",
            WS_TABSTOP | BS_OWNERDRAW as u32,
            CLOSE_TAB,
        );
        let mode_button = child(
            w!("BUTTON"),
            mode.label(),
            WS_TABSTOP | BS_OWNERDRAW as u32,
            MODE_MENU,
        );
        let home_label = if mode == Mode::Web {
            let label = child(w!("STATIC"), "Адрес сайта", 0, HOME_LABEL);
            if label.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            ShowWindow(label, SW_HIDE);
            label
        } else {
            null_mut()
        };
        let banner = child(
            w!("STATIC"),
            "Пиратский трактир — Каюта капитана",
            13,
            BANNER,
        );
        let query = child(
            w!("EDIT"),
            "",
            WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
            QUERY_ID,
        );
        let submit = child(
            w!("BUTTON"),
            "Найти",
            WS_TABSTOP | BS_OWNERDRAW as u32,
            SEARCH,
        );
        let buttons = [
            if THEME.get() == Theme::Pirate {
                "☠"
            } else {
                "GG"
            },
            "←",
            "→",
            "↻",
            "Перейти",
            "Вид",
        ];
        let buttons = std::array::from_fn(|i| {
            child(
                w!("BUTTON"),
                buttons[i],
                WS_TABSTOP | BS_OWNERDRAW as u32,
                i + 1,
            )
        });
        let edit = child(w!("EDIT"), "", ES_AUTOHSCROLL as u32 | WS_TABSTOP, 7);
        let page = child(
            if mode == Mode::Reader {
                w!("RICHEDIT50W")
            } else {
                w!("STATIC")
            },
            "",
            (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | ES_NOHIDESEL) as u32
                | WS_VSCROLL
                | WS_TABSTOP,
            8,
        );
        let status = child(w!("STATIC"), "", 0, 9);
        if [
            edit,
            page,
            status,
            tabs,
            plus,
            close,
            query,
            submit,
            banner,
            mode_button,
        ]
        .into_iter()
        .chain(buttons)
        .any(|h| h.is_null())
        {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let dpi = GetDpiForWindow(frame).max(96) as i32;
        let font = CreateFontW(
            -16 * dpi / 96,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            w!("Segoe UI"),
        );
        for h in
            buttons
                .into_iter()
                .chain([edit, status, tabs, plus, close, query, submit, mode_button])
        {
            SendMessageW(h, WM_SETFONT, font as usize, 0);
        }
        if !home_label.is_null() {
            SendMessageW(home_label, WM_SETFONT, font as usize, 0);
        }
        SendMessageW(edit, EM_SETLIMITTEXT, crate::MAX_URL, 0);
        SendMessageW(edit, EM_SETCUEBANNER, 1, w!("Введите адрес сайта") as isize);
        SendMessageW(edit, EM_SETMARGINS, 3, 8 | (8 << 16));

        SendMessageW(query, EM_SETLIMITTEXT, crate::MAX_URL, 0);
        SendMessageW(query, EM_SETMARGINS, 3, 10 | (10 << 16));

        ShowWindow(banner, SW_HIDE);
        ShowWindow(query, SW_HIDE);
        ShowWindow(submit, SW_HIDE);
        Ok(Self {
            frame,
            mode,
            mode_button,
            home_label,
            banner,
            tabs,
            plus,
            close,
            query,
            submit,
            edit,
            page,
            status,
            buttons,
            font,
            dpi,
        })
    }

    pub unsafe fn layout(&self) {
        let s = |n: i32| n * self.dpi / 96;
        let mut r = RECT::default();
        GetClientRect(self.frame, &mut r);
        let (w, h) = (r.right, r.bottom);
        let place = |wnd, x, y, width, height| MoveWindow(wnd, x, y, width, height, 1);
        for (i, (x, width)) in [(12, 38), (54, 34), (90, 34), (126, 34)]
            .into_iter()
            .enumerate()
        {
            place(self.buttons[i], s(x), s(46), s(width), s(32));
        }
        place(self.edit, s(174), s(51), (w - s(278)).max(s(40)), s(24));
        place(self.buttons[4], w - s(94), s(46), s(32), s(32));
        place(self.buttons[5], w - s(58), s(46), s(48), s(34));
        let tab_width = s(145);
        let count = SendMessageW(self.tabs, TCM_GETITEMCOUNT, 0, 0) as i32;
        let width = (count.saturating_mul(tab_width + s(5)) + s(16)).min(w - s(210));
        SendMessageW(
            self.tabs,
            TCM_SETITEMSIZE,
            0,
            (tab_width | (s(23) << 16)) as isize,
        );
        place(self.tabs, s(12), s(8), width, s(28));
        place(self.plus, width + s(18), s(7), s(34), s(28));
        place(self.close, width + s(56), s(7), s(34), s(28));
        place(self.mode_button, w - s(102), s(7), s(90), s(28));
        let search = GetWindowLongW(self.query, GWL_STYLE) as u32 & WS_VISIBLE != 0;
        let hero = GetWindowLongW(self.banner, GWL_STYLE) as u32 & WS_VISIBLE != 0;
        if !self.home_label.is_null() {
            ShowWindow(self.home_label, if search { SW_SHOW } else { SW_HIDE });
        }
        let top = if hero {
            let m = ((w - s(890)) / 2).max(s(16));
            place(self.banner, m, s(90), w - 2 * m, s(96));
            194
        } else if search {
            124
        } else {
            84
        };
        if self.mode == Mode::Web && search {
            let width = (w - s(72)).min(s(620));
            let x = (w - width) / 2;
            let y = (h / 2 - s(86)).max(s(90));
            if hero {
                place(self.banner, x, y, width, s(96));
            }
            let input_y = if hero { y + s(111) } else { y + s(40) };
            place(self.home_label, x, input_y, width, s(21));
            let input_y = input_y + s(24);
            place(self.query, x, input_y, width - s(94), s(32));
            place(self.submit, x + width - s(84), input_y, s(84), s(32));
        } else if search {
            place(self.query, s(22), s(88), w - s(124), s(25));
            place(self.submit, w - s(90), s(84), s(76), s(32));
        }
        let ph = (h - s(top + 30)).max(1);
        place(self.page, 0, s(top), w, ph);
        let margin = ((w - s(790)) / 2).max(s(24));
        let rc = RECT {
            left: margin,
            top: s(30),
            right: (w - margin - s(16)).max(margin + 1),
            bottom: ph - s(12),
        };
        if self.mode == Mode::Reader {
            SendMessageW(self.page, EM_SETRECT, 0, &rc as *const _ as isize);
        }
        place(self.status, s(17), h - s(25), w - s(34), s(24));
    }

    pub unsafe fn tab_label(&self, i: usize, label: &str, insert: bool) {
        let mut name = wide(&label.chars().take(48).collect::<String>());
        let item = TCITEMW {
            mask: TCIF_TEXT,
            pszText: name.as_mut_ptr(),
            ..Default::default()
        };
        SendMessageW(
            self.tabs,
            if insert {
                TCM_INSERTITEMW
            } else {
                TCM_SETITEMW
            },
            i,
            &item as *const _ as isize,
        );
    }

    pub unsafe fn address_focus(&self) {
        SetFocus(self.edit);
        SendMessageW(self.edit, EM_SETSEL, 0, -1);
    }

    pub unsafe fn menu(&self, points: i32) {
        let menu = CreatePopupMenu();
        for (id, label, flags) in [
            (
                PIRATE,
                "Пиратский трактир",
                if THEME.get() == Theme::Pirate {
                    MF_CHECKED
                } else {
                    0
                },
            ),
            (
                LIGHT,
                "Светлая тема",
                if THEME.get() == Theme::Light {
                    MF_CHECKED
                } else {
                    0
                },
            ),
            (RESET, "Стандартный масштаб    Ctrl+0", 0),
            (
                DARK,
                "Тёмная тема",
                if THEME.get() == Theme::Dark {
                    MF_CHECKED
                } else {
                    0
                },
            ),
            (
                LARGER,
                "Крупнее     Ctrl +",
                if points >= 24 { MF_GRAYED } else { 0 },
            ),
            (
                SMALLER,
                "Мельче       Ctrl −",
                if points <= 9 { MF_GRAYED } else { 0 },
            ),
        ] {
            AppendMenuW(menu, MF_STRING | flags, id, wide(label).as_ptr());
        }
        let mut r = RECT::default();
        GetWindowRect(self.buttons[5], &mut r);
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTALIGN,
            r.right,
            r.bottom,
            0,
            self.frame,
            null(),
        );
        DestroyMenu(menu);
        if id != 0 {
            PostMessageW(self.frame, ACTION, id as usize, 0);
        }
    }
}
