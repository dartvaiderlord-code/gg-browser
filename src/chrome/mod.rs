//! Native window controls shared by both Windows engines. HWNDs belong to the UI thread.
#![allow(unsafe_op_in_unsafe_fn, clippy::missing_safety_doc)]
mod mode;
pub mod options;
mod pirate;
mod tabs;
use crate::settings::{Home, Settings};
pub use mode::*;
use options::DIAL_BASE;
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
    pub field: u32,
    pub line: u32,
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
                rail: rgb(36, 32, 29),
                paper: rgb(25, 23, 21),
                ink: rgb(243, 235, 222),
                field: rgb(48, 43, 38),
                line: rgb(79, 69, 58),
                muted: rgb(184, 171, 153),
                accent: rgb(231, 181, 93),
                link: rgb(228, 185, 112),
            }
        } else if THEME.get() == Theme::Dark {
            Self {
                rail: rgb(31, 38, 39),
                paper: rgb(22, 28, 29),
                ink: rgb(229, 236, 229),
                field: rgb(47, 55, 56),
                line: rgb(73, 85, 85),
                muted: rgb(153, 172, 168),
                accent: rgb(155, 223, 180),
                link: rgb(142, 214, 190),
            }
        } else {
            Self {
                rail: rgb(232, 237, 231),
                paper: rgb(252, 253, 248),
                ink: rgb(29, 48, 44),
                field: rgb(247, 249, 245),
                line: rgb(192, 204, 193),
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
    if (DIAL_BASE..DIAL_BASE + 4).contains(&id) {
        let saved = SaveDC(dc);
        let mut r = item.rcItem;
        FillRect(dc, &r, brush(dc, p.paper));
        SelectObject(dc, brush(dc, p.field));
        SelectObject(dc, GetStockObject(DC_PEN));
        SetDCPenColor(
            dc,
            if item.itemState & (ODS_FOCUS | ODS_SELECTED) != 0 {
                p.accent
            } else {
                p.line
            },
        );
        RoundRect(dc, r.left, r.top, r.right, r.bottom, 12, 12);
        SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as _);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, p.ink);
        InflateRect(&mut r, -7, 0);
        DrawTextW(
            dc,
            wide(&value(item.hwndItem)).as_ptr(),
            -1,
            &mut r,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        RestoreDC(dc, saved);
        return;
    }
    if id == BANNER {
        pirate::banner(item);
        return;
    }
    let home = is_start_page(GetParent(item.hwndItem));
    let primary = id == GO && home || id == SEARCH;
    let base = if home && id == GO { p.field } else { p.rail };
    let bg = if primary {
        p.accent
    } else if item.itemState & (ODS_SELECTED | ODS_HOTLIGHT) != 0 || id == MODE_MENU {
        p.field
    } else {
        base
    };
    FillRect(dc, &item.rcItem, brush(dc, base));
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
        } else if primary {
            rgb(23, 55, 38)
        } else {
            p.ink
        },
    );
    if id == BRAND && THEME.get() == Theme::Pirate {
        let size = rect.bottom - rect.top - 6;
        pirate::flag(dc, (rect.right - size) / 2, 3, size);
    } else if matches!(id, NEW_TAB | CLOSE_TAB | MENU | BACK | FORWARD) {
        let cx = (rect.left + rect.right) / 2;
        let cy = (rect.top + rect.bottom) / 2;
        let d = ((rect.bottom - rect.top) * 5 / 30).max(3);
        let color = if item.itemState & ODS_DISABLED != 0 {
            p.line
        } else {
            p.ink
        };
        SelectObject(dc, GetStockObject(DC_PEN));
        SetDCPenColor(dc, color);
        let line = |x1, y1, x2, y2| {
            MoveToEx(dc, cx + x1, cy + y1, null_mut());
            LineTo(dc, cx + x2, cy + y2);
        };
        match id {
            NEW_TAB => {
                line(-d, 0, d + 1, 0);
                line(0, -d, 0, d + 1);
            }
            CLOSE_TAB => {
                line(-d, -d, d + 1, d + 1);
                line(-d, d, d + 1, -d - 1);
            }
            MENU => {
                SelectObject(dc, brush(dc, color));
                for x in [-d, 0, d] {
                    Ellipse(dc, cx + x - 1, cy - 1, cx + x + 2, cy + 2);
                }
            }
            BACK | FORWARD => {
                let dir = if id == BACK { -1 } else { 1 };
                line(-dir * d, 0, dir * d, 0);
                line(0, -d, dir * d, 0);
                line(dir * d, 0, 0, d);
            }
            _ => {}
        }
    } else if matches!(id, RELOAD | GO) {
        let x = (rect.left + rect.right) / 2;
        let y = (rect.top + rect.bottom) / 2;
        let r = ((rect.bottom - rect.top) * 7 / 32).max(4);
        SelectObject(dc, GetStockObject(DC_PEN));
        SetDCPenColor(dc, if primary { rgb(50, 36, 19) } else { p.ink });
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

unsafe fn is_start_page(frame: HWND) -> bool {
    let label = GetDlgItem(frame, HOME_LABEL as i32);
    !label.is_null() && GetWindowLongW(label, GWL_STYLE) as u32 & WS_VISIBLE != 0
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
            let scale = GetDpiForWindow(hwnd).max(96) as i32;
            let home = is_start_page(hwnd);
            rect.bottom = (if home { 44 } else { 88 }) * scale / 96;
            FillRect(dc, &rect, brush(dc, p.rail));
            let edge = RECT {
                top: rect.bottom - 1,
                ..rect
            };
            FillRect(dc, &edge, brush(dc, p.line));
            let edit = GetDlgItem(hwnd, 7);
            if !edit.is_null() {
                let saved = SaveDC(dc);
                GetWindowRect(edit, &mut rect);
                MapWindowPoints(null_mut(), hwnd, (&mut rect as *mut RECT).cast(), 2);
                let s = |n: i32| n * scale / 96;
                rect.left -= s(14);
                rect.right += s(if home { 60 } else { 10 });
                rect.top -= s(if home { 13 } else { 6 });
                rect.bottom += s(if home { 12 } else { 6 });
                SelectObject(dc, brush(dc, p.field));
                SelectObject(dc, GetStockObject(DC_PEN));
                SetDCPenColor(dc, p.line);
                RoundRect(
                    dc,
                    rect.left,
                    rect.top,
                    rect.right,
                    rect.bottom,
                    s(16),
                    s(16),
                );
                RestoreDC(dc, saved);
            }
            1
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let dc = wp as HDC;
            let p = Palette::current();
            let bg = if msg == WM_CTLCOLOREDIT {
                p.field
            } else {
                p.paper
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
        WM_SETTINGCHANGE if wp == SPI_SETCLIENTAREAANIMATION as usize => {
            PostMessageW(hwnd, options::OPTIONS_CHANGED, 0, 0);
            0
        }
        WM_NOTIFY => {
            let header = &*(lp as *const NMHDR);
            if header.idFrom == TABS_ID && header.code == TCN_SELCHANGE {
                let index = SendMessageW(header.hwndFrom, TCM_GETCURSEL, 0, 0);
                PostMessageW(hwnd, SWITCH, index as usize, 0);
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

pub const BOOKMARKS: usize = 90;
pub const SAVE_BOOKMARK: usize = 91;
pub const SAVE_TILE: usize = 92;
pub const REMOVE_BOOKMARK: usize = 93;
pub const REMOVE_TILE: usize = 94;
pub const MORE_TILES: usize = 95;
pub const RESTORE_SESSION: usize = 97;
pub const REOPEN: usize = 96;
pub struct Controls {
    pub settings: Settings,
    dial: [HWND; 4],
    more_tiles: HWND,
    pub extra_tiles: Vec<crate::settings::Shortcut>,
    pub dial_page: usize,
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
            WS_TABSTOP | TCS_SINGLELINE | TCS_FIXEDWIDTH | WS_CLIPCHILDREN,
            TABS_ID,
        );
        tabs::install(tabs)?;
        let close = child(
            w!("BUTTON"),
            "Закрыть вкладку",
            WS_TABSTOP | BS_OWNERDRAW as u32,
            CLOSE_TAB,
        );
        let plus = child(
            w!("BUTTON"),
            "Новая вкладка",
            WS_TABSTOP | BS_OWNERDRAW as u32,
            NEW_TAB,
        );
        let mode_button = child(
            w!("BUTTON"),
            mode.label(),
            WS_TABSTOP | BS_OWNERDRAW as u32,
            MODE_MENU,
        );
        let settings = options::load();
        options::apply(&settings);
        let home_label = child(w!("STATIC"), "Адрес или поиск", 0, HOME_LABEL);
        let dial = std::array::from_fn(|i| {
            child(
                w!("BUTTON"),
                &settings.shortcuts[i].name,
                WS_TABSTOP | BS_OWNERDRAW as u32,
                DIAL_BASE + i,
            )
        });
        if home_label.is_null() || dial.iter().any(|h| h.is_null()) {
            return Err(std::io::Error::last_os_error().to_string());
        }
        for h in dial.into_iter().chain([home_label]) {
            ShowWindow(h, SW_HIDE);
        }
        let more_tiles = child(w!("BUTTON"), "Ещё сайты…", WS_TABSTOP, MORE_TILES);
        ShowWindow(more_tiles, SW_HIDE);
        let banner = child(
            w!("STATIC"),
            "Пиратский трактир — Каюта капитана",
            13,
            BANNER,
        );
        let (query, submit) = if mode == Mode::Reader {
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
            if query.is_null() || submit.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            (query, submit)
        } else {
            (null_mut(), null_mut())
        };
        let buttons = [
            if THEME.get() == Theme::Pirate {
                "☠"
            } else {
                "GG"
            },
            "Назад",
            "Вперёд",
            "Обновить",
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
        if [edit, page, status, tabs, plus, close, banner, mode_button]
            .into_iter()
            .chain(buttons)
            .any(|h| h.is_null())
        {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let tips = CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            null(),
            WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
            0,
            0,
            0,
            0,
            frame,
            null_mut(),
            instance,
            null(),
        );
        if !tips.is_null() {
            for (control, label) in [
                (close, w!("Закрыть вкладку (Ctrl+W)")),
                (plus, w!("Новая вкладка (Ctrl+T)")),
                (buttons[0], w!("Начальная страница")),
                (buttons[1], w!("Назад (Alt+←)")),
                (buttons[2], w!("Вперёд (Alt+→)")),
                (buttons[3], w!("Обновить (F5)")),
                (buttons[4], w!("Перейти (Enter)")),
                (buttons[5], w!("Оформление и масштаб")),
                (mode_button, w!("Выбрать режим браузера")),
            ] {
                let tool = TTTOOLINFOW {
                    cbSize: size_of::<TTTOOLINFOW>() as u32,
                    uFlags: TTF_IDISHWND | TTF_SUBCLASS,
                    hwnd: frame,
                    uId: control as usize,
                    lpszText: label.cast_mut(),
                    ..Default::default()
                };
                SendMessageW(tips, TTM_ADDTOOLW, 0, &tool as *const _ as isize);
            }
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
        SendMessageW(
            edit,
            EM_SETCUEBANNER,
            1,
            w!("Введите адрес или поисковый запрос") as isize,
        );
        SendMessageW(edit, EM_SETMARGINS, 3, 8 | (8 << 16));

        SendMessageW(query, EM_SETLIMITTEXT, crate::MAX_URL, 0);
        SendMessageW(query, EM_SETMARGINS, 3, 10 | (10 << 16));

        ShowWindow(banner, SW_HIDE);
        ShowWindow(query, SW_HIDE);
        ShowWindow(submit, SW_HIDE);
        SendMessageW(more_tiles, WM_SETFONT, font as usize, 0);
        for h in dial {
            SendMessageW(h, WM_SETFONT, font as usize, 0);
        }
        Ok(Self {
            settings,
            dial,
            more_tiles,
            extra_tiles: Vec::new(),
            dial_page: 0,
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

    pub fn tiles(&self) -> &[crate::settings::Shortcut] {
        if self.dial_page == 0 {
            &self.settings.shortcuts
        } else {
            self.extra_tiles
                .chunks(4)
                .nth(self.dial_page - 1)
                .unwrap_or_default()
        }
    }
    pub unsafe fn start_page(&self, home: bool) {
        ShowWindow(
            self.more_tiles,
            if home && !self.extra_tiles.is_empty() && self.settings.home == Home::Dial {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
        ShowWindow(self.home_label, if home { SW_SHOW } else { SW_HIDE });
        ShowWindow(
            self.banner,
            if home && self.settings.home == Home::Dial {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
        title(
            self.more_tiles,
            &format!(
                "Следующая страница  →     {} / {}",
                self.dial_page + 1,
                self.extra_tiles.len().div_ceil(4) + 1
            ),
        );
        for (i, h) in self.dial.iter().enumerate() {
            if let Some(tile) = self.tiles().get(i) {
                title(*h, &tile.name);
            }
            ShowWindow(
                *h,
                if home
                    && self.settings.home == Home::Dial
                    && self.tiles().get(i).is_some_and(|t| !t.url.is_empty())
                {
                    SW_SHOW
                } else {
                    SW_HIDE
                },
            );
        }
        for &button in &self.buttons[..4] {
            ShowWindow(button, if home { SW_HIDE } else { SW_SHOW });
        }
        InvalidateRect(self.frame, null(), 1);
    }

    pub unsafe fn reload_settings(&mut self) {
        self.settings = options::load();
        options::apply(&self.settings);
        for (h, shortcut) in self.dial.iter().zip(&self.settings.shortcuts) {
            title(*h, &shortcut.name);
        }
    }
    pub unsafe fn layout(&self) {
        let s = |n: i32| n * self.dpi / 96;
        let mut rect = RECT::default();
        GetClientRect(self.frame, &mut rect);
        let (w, h) = (rect.right, rect.bottom);
        let place = |wnd, x, y, width, height| MoveWindow(wnd, x, y, width, height, 1);
        let count = SendMessageW(self.tabs, TCM_GETITEMCOUNT, 0, 0) as i32;
        let available = (w - s(245)).max(s(140));
        let tab_width = ((available - s(16)) / count.max(1) - s(4)).clamp(s(84), s(168));
        let width = (count.saturating_mul(tab_width + s(4)) + s(16)).min(available);
        SendMessageW(
            self.tabs,
            TCM_SETITEMSIZE,
            0,
            (tab_width | (s(32) << 16)) as isize,
        );
        place(self.tabs, s(8), s(5), width, s(34));
        place(self.close, width + s(12), s(6), s(31), s(32));
        place(self.plus, width + s(45), s(6), s(31), s(32));
        place(self.mode_button, w - s(140), s(7), s(91), s(29));
        place(self.buttons[MENU - 1], w - s(44), s(6), s(32), s(32));
        let home = is_start_page(self.frame);
        let search = self.mode == Mode::Reader
            && GetWindowLongW(self.query, GWL_STYLE) as u32 & WS_VISIBLE != 0;
        let hero = GetWindowLongW(self.banner, GWL_STYLE) as u32 & WS_VISIBLE != 0;
        let top = if home {
            let width = (w - s(80)).min(s(576));
            let left = (w - width) / 2;
            let y = ((h - s(if self.settings.home == Home::Dial {
                228
            } else {
                175
            })) / 2)
                .max(s(47));
            place(self.banner, left, y, width, s(62));
            place(self.home_label, left, y + s(80), width, s(21));
            place(self.edit, left + s(14), y + s(118), width - s(74), s(24));
            place(
                self.buttons[GO - 1],
                left + width - s(43),
                y + s(114),
                s(33),
                s(32),
            );
            place(self.more_tiles, left, y + s(213), width, s(28));
            let count = self
                .tiles()
                .iter()
                .filter(|s| !s.url.is_empty())
                .count()
                .max(1) as i32;
            let tile = (width - s(8) * (count - 1)) / count;
            let mut x = left;
            for (i, h) in self.dial.iter().enumerate() {
                if self.tiles().get(i).is_some_and(|t| !t.url.is_empty()) {
                    place(*h, x, y + s(169), tile, s(39));
                    x += tile + s(8);
                }
            }
            44
        } else {
            for (i, x) in [12, 50, 86, 122].into_iter().enumerate() {
                place(self.buttons[i], s(x), s(49), s(32), s(32));
            }
            place(self.edit, s(178), s(53), (w - s(237)).max(s(40)), s(23));
            place(self.buttons[GO - 1], w - s(42), s(49), s(32), s(32));
            if hero {
                let margin = ((w - s(790)) / 2).max(s(24));
                place(self.banner, margin, s(102), w - 2 * margin, s(62));
                168
            } else if search {
                place(self.query, s(22), s(96), w - s(124), s(28));
                place(self.submit, w - s(90), s(94), s(76), s(32));
                134
            } else {
                88
            }
        };
        let footer = if GetWindowLongW(self.status, GWL_STYLE) as u32 & WS_VISIBLE != 0 {
            30
        } else {
            0
        };
        let ph = (h - s(top + footer)).max(1);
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
        AppendMenuW(menu, MF_STRING, options::OPTIONS, w!("Настройки…"));
        if self.mode == Mode::Web {
            for (name, commands) in [
                (
                    "Закладки",
                    &[
                        (BOOKMARKS, "Открыть закладку…"),
                        (SAVE_BOOKMARK, "Добавить текущий сайт    Ctrl+D"),
                        (REMOVE_BOOKMARK, "Удалить закладку…"),
                    ][..],
                ),
                (
                    "Экспресс-панель",
                    &[
                        (SAVE_TILE, "Добавить текущий сайт"),
                        (REMOVE_TILE, "Удалить дополнительный ярлык…"),
                    ][..],
                ),
            ] {
                let submenu = CreatePopupMenu();
                for &(id, label) in commands {
                    AppendMenuW(submenu, MF_STRING, id, wide(label).as_ptr());
                }
                AppendMenuW(menu, MF_POPUP, submenu as usize, wide(name).as_ptr());
            }
            AppendMenuW(
                menu,
                MF_STRING,
                REOPEN,
                w!("Вернуть закрытую вкладку    Ctrl+Shift+T"),
            );
            let checked =
                preference_file().is_some_and(|p| p.with_file_name("restore-web").is_file());
            AppendMenuW(
                menu,
                if checked { MF_CHECKED } else { MF_STRING },
                RESTORE_SESSION,
                w!("Восстанавливать вкладки при запуске"),
            );
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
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
