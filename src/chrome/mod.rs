//! Native controls live on the UI thread. WebView2 is created on the first site navigation.
#![allow(unsafe_op_in_unsafe_fn, clippy::missing_safety_doc)]
mod grid;
pub mod options;
mod tabs;
pub mod wallpaper;

use crate::settings::{Home, Settings};
use options::DIAL_BASE;
use std::{
    cell::Cell,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::*,
        UI::{
            Controls::*,
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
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
pub const OVERFLOW: usize = 19;
pub const STAR: usize = 22;
pub const HOME_SEARCH: usize = 23;
pub const ADD_TILE: usize = 24;
pub const CUSTOMIZE: usize = 25;
const SEARCH_FIELD: usize = 26;
const TOP: i32 = 91;
const STATUS_END_ELLIPSIS: u32 = 0x4000;

pub const ACTION: u32 = WM_APP + 1;
pub const LAYOUT: u32 = WM_APP + 3;
pub const SWITCH: u32 = WM_APP + 5;
pub const CLOSE_INDEX: u32 = WM_APP + 6;
pub const MOVE_TAB: u32 = WM_APP + 7;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | g << 8 | b << 16
}

#[derive(Clone, Copy)]
struct Palette {
    rail: u32,
    paper: u32,
    ink: u32,
    field: u32,
    line: u32,
    muted: u32,
    accent: u32,
    hover: u32,
    glow: u32,
}
thread_local! { pub static THEME: Cell<Theme> = const { Cell::new(Theme::Pirate) }; }
#[derive(Clone, Copy, PartialEq)]
pub enum Theme {
    Pirate,
    Dark,
    Light,
}

impl Palette {
    fn current() -> Self {
        match THEME.get() {
            Theme::Light => Self {
                rail: rgb(231, 235, 245),
                paper: rgb(251, 252, 255),
                ink: rgb(29, 36, 58),
                field: rgb(255, 255, 255),
                line: rgb(213, 220, 235),
                muted: rgb(87, 99, 125),
                accent: rgb(76, 97, 207),
                hover: rgb(220, 228, 251),
                glow: rgb(232, 238, 254),
            },
            Theme::Dark => Self {
                rail: rgb(26, 30, 41),
                paper: rgb(34, 39, 53),
                ink: rgb(240, 243, 255),
                field: rgb(42, 49, 66),
                line: rgb(62, 71, 94),
                muted: rgb(168, 180, 206),
                accent: rgb(153, 170, 255),
                hover: rgb(52, 61, 91),
                glow: rgb(42, 51, 81),
            },
            Theme::Pirate => Self {
                rail: rgb(28, 25, 25),
                paper: rgb(38, 32, 30),
                ink: rgb(251, 238, 219),
                field: rgb(48, 40, 37),
                line: rgb(83, 70, 61),
                muted: rgb(194, 174, 153),
                accent: rgb(235, 179, 104),
                hover: rgb(71, 54, 43),
                glow: rgb(60, 42, 34),
            },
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
    let theme = match THEME.get() {
        Theme::Dark => "dark",
        Theme::Light => "light",
        Theme::Pirate => "pirate",
    };
    std::fs::write(path, format!("{theme} {points}\n"))
}
pub fn message(text: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(text).as_ptr(),
            w!("GG Browser"),
            MB_ICONERROR,
        );
    }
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
unsafe fn rounded(dc: HDC, r: RECT, radius: i32, fill: u32, stroke: Option<u32>) {
    SelectObject(dc, brush(dc, fill));
    if let Some(color) = stroke {
        SelectObject(dc, GetStockObject(DC_PEN));
        SetDCPenColor(dc, color);
    } else {
        SelectObject(dc, GetStockObject(NULL_PEN));
    }
    RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
}
unsafe fn stroke(dc: HDC, points: &[(i32, i32)]) {
    let mut coords = [POINT::default(); 12];
    for (dst, &(x, y)) in coords.iter_mut().zip(points) {
        *dst = POINT { x, y };
    }
    Polyline(dc, coords.as_ptr(), points.len() as i32);
}
unsafe fn cross(dc: HDC, r: RECT, color: u32) {
    let x = (r.left + r.right) / 2;
    let y = (r.top + r.bottom) / 2;
    let d = ((r.bottom - r.top) / 6).max(3);
    SelectObject(dc, GetStockObject(DC_PEN));
    SetDCPenColor(dc, color);
    stroke(dc, &[(x - d, y - d), (x + d + 1, y + d + 1)]);
    stroke(dc, &[(x - d, y + d), (x + d + 1, y - d - 1)]);
}
unsafe fn icon(dc: HDC, r: RECT, id: usize, color: u32) {
    let x = (r.left + r.right) / 2;
    let y = (r.top + r.bottom) / 2;
    let d = ((r.bottom - r.top) * 5 / 29).max(4);
    let points = |p: &[(i32, i32)]| {
        let mut coords = [POINT::default(); 12];
        for (dst, &(a, b)) in coords.iter_mut().zip(p) {
            *dst = POINT {
                x: x + a * d / 5,
                y: y + b * d / 5,
            };
        }
        Polyline(dc, coords.as_ptr(), p.len() as i32);
    };
    SelectObject(dc, GetStockObject(DC_PEN));
    SetDCPenColor(dc, color);
    match id {
        NEW_TAB | ADD_TILE => {
            points(&[(-5, 0), (6, 0)]);
            points(&[(0, -5), (0, 6)]);
        }
        MENU => {
            SelectObject(dc, brush(dc, color));
            for a in [-d, 0, d] {
                Ellipse(dc, x + a - 1, y - 1, x + a + 2, y + 2);
            }
        }
        OVERFLOW => points(&[(-5, -2), (0, 3), (5, -2)]),
        BACK | FORWARD | GO | HOME_SEARCH => {
            let dir = if id == BACK { -1 } else { 1 };
            points(&[(-5 * dir, 0), (5 * dir, 0)]);
            points(&[(0, -5), (5 * dir, 0), (0, 5)]);
        }
        RELOAD => {
            Arc(
                dc,
                x - d,
                y - d,
                x + d + 1,
                y + d + 1,
                x + d,
                y - d,
                x + d,
                y,
            );
            points(&[(5, -6), (5, -1), (0, -1)]);
        }
        BRAND => points(&[(-6, 0), (0, -6), (6, 0), (4, 0), (4, 6), (-4, 6), (-4, 0)]),
        STAR => {
            points(&[
                (0, -7),
                (2, -2),
                (7, -2),
                (3, 1),
                (4, 7),
                (0, 4),
                (-4, 7),
                (-3, 1),
                (-7, -2),
                (-2, -2),
                (0, -7),
            ]);
        }
        _ => {}
    }
}
unsafe fn draw_button(item: &DRAWITEMSTRUCT) {
    let dc = item.hDC;
    let saved = SaveDC(dc);
    let id = item.CtlID as usize;
    if (tabs::FIRST..DIAL_BASE).contains(&id) {
        tabs::paint(item);
    } else if id >= DIAL_BASE || id == ADD_TILE {
        grid::paint(item);
    } else {
        let p = Palette::current();
        let hot = tabs::hovered(item.hwndItem) || item.itemState & ODS_SELECTED != 0;
        let r = item.rcItem;
        let field = matches!(id, GO | HOME_SEARCH | STAR);
        let primary = id == HOME_SEARCH;
        let base = if field {
            p.field
        } else if id == CUSTOMIZE {
            p.paper
        } else if id == NEW_TAB || id == OVERFLOW {
            p.rail
        } else {
            p.paper
        };
        FillRect(dc, &r, brush(dc, base));
        if primary || hot || id == CUSTOMIZE {
            rounded(
                dc,
                r,
                (r.bottom / 2).max(7),
                if primary || hot { p.hover } else { p.field },
                None,
            );
        }
        if id == CUSTOMIZE {
            let mut r = r;
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, p.ink);
            SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as _);
            DrawTextW(
                dc,
                w!("Оформление"),
                -1,
                &mut r,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        } else {
            icon(
                dc,
                r,
                id,
                if item.itemState & ODS_DISABLED != 0 {
                    p.line
                } else if primary {
                    p.accent
                } else {
                    p.ink
                },
            );
        }
        if item.itemState & ODS_FOCUS != 0 && item.itemState & ODS_NOFOCUSRECT == 0 {
            let mut r = r;
            InflateRect(&mut r, -3, -3);
            DrawFocusRect(dc, &r);
        }
    }
    RestoreDC(dc, saved);
}
unsafe fn magnifier(dc: HDC, x: i32, y: i32, radius: i32, color: u32) {
    SelectObject(dc, GetStockObject(DC_PEN));
    SelectObject(dc, GetStockObject(NULL_BRUSH));
    SetDCPenColor(dc, color);
    Ellipse(dc, x - radius, y - radius, x + radius + 1, y + radius + 1);
    stroke(
        dc,
        &[
            (x + radius - 1, y + radius - 1),
            (x + radius + 4, y + radius + 4),
        ],
    );
}

unsafe extern "system" fn edit_cue(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    _: usize,
    cue: usize,
) -> isize {
    let result = DefSubclassProc(hwnd, msg, wp, lp);
    if msg == WM_PAINT && GetWindowTextLengthW(hwnd) == 0 {
        let dc = GetDC(hwnd);
        if !dc.is_null() {
            let saved = SaveDC(dc);
            let mut bounds = RECT::default();
            GetClientRect(hwnd, &mut bounds);
            bounds.left += 2;
            SelectObject(dc, SendMessageW(hwnd, WM_GETFONT, 0, 0) as _);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, Palette::current().muted);
            DrawTextW(
                dc,
                cue as _,
                -1,
                &mut bounds,
                DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            RestoreDC(dc, saved);
            ReleaseDC(hwnd, dc);
        }
    }
    result
}

unsafe fn in_frame(hwnd: HWND, child: HWND) -> RECT {
    let mut r = RECT::default();
    GetWindowRect(child, &mut r);
    MapWindowPoints(null_mut(), hwnd, (&mut r as *mut RECT).cast(), 2);
    r
}
unsafe fn gradient(dc: HDC, r: RECT, start: u32, end: u32) {
    let vertex = |x, y, c: u32| TRIVERTEX {
        x,
        y,
        Red: (c as u16 & 255) << 8,
        Green: ((c >> 8) as u16 & 255) << 8,
        Blue: ((c >> 16) as u16 & 255) << 8,
        Alpha: 0,
    };
    let mut points = [vertex(r.left, r.top, start), vertex(r.right, r.bottom, end)];
    let mesh = GRADIENT_RECT {
        UpperLeft: 0,
        LowerRight: 1,
    };
    GdiGradientFill(
        dc,
        points.as_mut_ptr(),
        2,
        (&mesh as *const GRADIENT_RECT).cast(),
        1,
        GRADIENT_FILL_RECT_V,
    );
}
unsafe fn paint_frame(hwnd: HWND, dc: HDC) {
    let saved = SaveDC(dc);
    let p = Palette::current();
    let mut rect = RECT::default();
    GetClientRect(hwnd, &mut rect);
    let s = |n| n * GetDpiForWindow(hwnd).max(96) as i32 / 96;
    let photo = !GetPropW(hwnd, w!("GG.DialWallpaper")).is_null();
    let search = GetDlgItem(hwnd, SEARCH_FIELD as i32);
    let dial = !search.is_null() && GetWindowLongW(search, GWL_STYLE) as u32 & WS_VISIBLE != 0;
    let content = RECT {
        top: s(TOP),
        ..rect
    };
    if photo {
        wallpaper::paint(dc, rect, content.top);
    } else if dial {
        gradient(dc, content, p.glow, p.paper);
    } else {
        FillRect(dc, &content, brush(dc, p.paper));
    }
    FillRect(
        dc,
        &RECT {
            bottom: s(44),
            ..rect
        },
        brush(dc, p.rail),
    );
    FillRect(
        dc,
        &RECT {
            top: s(44),
            bottom: s(TOP),
            ..rect
        },
        brush(dc, p.paper),
    );
    FillRect(
        dc,
        &RECT {
            top: s(TOP) - 1,
            bottom: s(TOP),
            ..rect
        },
        brush(dc, p.line),
    );
    let editor = GetDlgItem(hwnd, 7);
    if !editor.is_null() {
        let mut r = in_frame(hwnd, editor);
        r.left -= s(12);
        r.right += s(72);
        r.top -= s(5);
        r.bottom += s(5);
        rounded(
            dc,
            r,
            s(17),
            p.field,
            Some(if editor == GetFocus() {
                p.accent
            } else {
                p.line
            }),
        );
    }
    if dial {
        let mut r = in_frame(hwnd, search);
        r.left -= s(44);
        r.right += s(55);
        r.top -= s(12);
        r.bottom += s(12);
        rounded(
            dc,
            r,
            s(30),
            p.field,
            Some(if search == GetFocus() {
                p.accent
            } else {
                p.line
            }),
        );
        magnifier(dc, r.left + s(22), (r.top + r.bottom) / 2, s(6), p.muted);
        if !photo && r.top > s(156) {
            let mut label = RECT {
                left: r.left,
                top: r.bottom + s(18),
                right: r.right,
                bottom: r.bottom + s(41),
            };
            SelectObject(dc, GetPropW(hwnd, w!("GG.LabelFont")));
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, p.muted);
            DrawTextW(
                dc,
                w!("Быстрый доступ"),
                -1,
                &mut label,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER,
            );
            let y = r.top - s(47);
            let wordmark = RECT {
                left: r.left,
                top: y - s(22),
                right: r.right,
                bottom: y + s(22),
            };
            let font = GetPropW(hwnd, w!("GG.HeroFont"));
            if !font.is_null() {
                SelectObject(dc, font);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, p.ink);
                let mark = if THEME.get() == Theme::Pirate {
                    w!("Пиратский трактир")
                } else {
                    w!("GG Browser")
                };
                let mut title = wordmark;
                DrawTextW(
                    dc,
                    mark,
                    -1,
                    &mut title,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER,
                );
            }
        }
    }
    RestoreDC(dc, saved);
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_COMMAND if lp != 0 && wp >> 16 == BN_CLICKED as usize => {
            let id = wp & 0xffff;
            if (tabs::FIRST..DIAL_BASE).contains(&id) {
                tabs::command(hwnd, lp as HWND, id);
            } else {
                PostMessageW(hwnd, ACTION, id, 0);
            }
            0
        }
        WM_COMMAND if matches!((wp >> 16) as u32, EN_SETFOCUS | EN_KILLFOCUS) => {
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_SIZE | WM_MOVE => {
            PostMessageW(hwnd, LAYOUT, 0, 0);
            0
        }
        WM_GETMINMAXINFO => {
            let scale = GetDpiForWindow(hwnd).max(96) as i32;
            (*(lp as *mut MINMAXINFO)).ptMinTrackSize = POINT {
                x: 510 * scale / 96,
                y: 320 * scale / 96,
            };
            0
        }
        WM_VSCROLL if lp != 0 && GetDlgCtrlID(lp as HWND) == grid::SCROLL => {
            grid::scroll(hwnd, (wp & 0xffff) as i32, 0);
            0
        }
        WM_MOUSEWHEEL if IsWindowVisible(GetDlgItem(hwnd, grid::SCROLL)) != 0 => {
            grid::scroll(hwnd, -1, -((wp >> 16) as i16 as i32).signum());
            0
        }
        WM_DRAWITEM => {
            draw_button(&*(lp as *const DRAWITEMSTRUCT));
            1
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            paint_frame(hwnd, dc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let dc = wp as HDC;
            let p = Palette::current();
            let input = msg == WM_CTLCOLOREDIT;
            let bg = if input { p.field } else { p.paper };
            SetBkColor(dc, bg);
            SetTextColor(dc, if input { p.ink } else { p.muted });
            brush(dc, bg) as isize
        }
        WM_DESTROY => {
            RemovePropW(hwnd, w!("GG.HeroFont"));
            RemovePropW(hwnd, w!("GG.LabelFont"));
            RemovePropW(hwnd, w!("GG.DialWallpaper"));
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn child(
    frame: HWND,
    class: windows_sys::core::PCWSTR,
    label: &str,
    style: u32,
    id: usize,
) -> HWND {
    CreateWindowExW(
        0,
        class,
        wide(label).as_ptr(),
        WS_CHILD | style,
        0,
        0,
        0,
        0,
        frame,
        id as _,
        GetModuleHandleW(null()),
        null(),
    )
}

unsafe fn popup(frame: HWND, anchor: HWND, menu: HMENU) -> usize {
    let mut bounds = RECT::default();
    GetWindowRect(anchor, &mut bounds);
    let id = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTALIGN,
        bounds.right,
        bounds.bottom,
        0,
        frame,
        null(),
    );
    DestroyMenu(menu);
    id as usize
}

unsafe fn font(height: i32, weight: u32) -> HFONT {
    CreateFontW(
        -height,
        0,
        0,
        0,
        weight as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        0,
        0,
        CLEARTYPE_QUALITY as u32,
        0,
        w!("Segoe UI"),
    )
}

pub const BOOKMARKS: usize = 90;
pub const SAVE_BOOKMARK: usize = 91;
pub const SAVE_TILE: usize = 92;
pub const REMOVE_BOOKMARK: usize = 93;
pub const REMOVE_TILE: usize = 94;
pub const WALLPAPER: usize = 98;
pub const CLEAR_WALLPAPER: usize = 99;
pub const RESTORE_SESSION: usize = 97;
pub const REOPEN: usize = 96;
pub struct Controls {
    pub settings: Settings,
    grid: grid::Grid,
    scroll: HWND,
    pub extra_tiles: Vec<crate::settings::Shortcut>,
    strip: tabs::Strip,
    pub frame: HWND,
    pub edit: HWND,
    pub search: HWND,
    pub page: HWND,
    pub status: HWND,
    plus: HWND,
    overflow: HWND,
    star: HWND,
    search_go: HWND,
    customize: HWND,
    pub buttons: [HWND; 6],
    pub font: HFONT,
    hero_font: HFONT,
    pub dpi: i32,
}

impl Drop for Controls {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.font);
            DeleteObject(self.hero_font);
        }
    }
}

impl Controls {
    pub unsafe fn new() -> Result<Self, String> {
        SetProcessDPIAware();
        let instance = GetModuleHandleW(null());
        let class = w!("GGWebWindow");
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
            1160,
            780,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if frame.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let init = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&init);
        let button = |label, id| tabs::button(frame, label, id);
        let settings = options::load();
        options::apply(&settings);
        wallpaper::load();
        let plus = button("Новая вкладка", NEW_TAB);
        let overflow = button("Все вкладки", OVERFLOW);
        let star = button("Добавить в закладки", STAR);
        let search_go = button("Поиск", HOME_SEARCH);
        let customize = button("Оформление экспресс-панели", CUSTOMIZE);
        let buttons = [
            "Начальная страница",
            "Назад",
            "Вперёд",
            "Обновить",
            "Перейти",
            "Меню браузера",
        ];
        let buttons = std::array::from_fn(|i| button(buttons[i], i + 1));
        let edit = child(
            frame,
            w!("EDIT"),
            "",
            ES_AUTOHSCROLL as u32 | WS_TABSTOP | WS_VISIBLE,
            7,
        );
        let search = child(
            frame,
            w!("EDIT"),
            "",
            ES_AUTOHSCROLL as u32 | WS_TABSTOP,
            SEARCH_FIELD,
        );
        let page = child(frame, w!("STATIC"), "", 0, 8);
        let status = child(frame, w!("STATIC"), "", STATUS_END_ELLIPSIS, 9);
        let scroll = child(
            frame,
            w!("SCROLLBAR"),
            "",
            WS_TABSTOP | SBS_VERT as u32,
            grid::SCROLL as usize,
        );
        if [
            plus, overflow, star, search_go, customize, edit, search, page, status, scroll,
        ]
        .into_iter()
        .chain(buttons)
        .any(|h| h.is_null())
        {
            let error = std::io::Error::last_os_error();
            DestroyWindow(frame);
            return Err(error.to_string());
        }
        let dpi = GetDpiForWindow(frame).max(96) as i32;
        let label_font = font(14 * dpi / 96, FW_NORMAL);
        let hero_font = font(38 * dpi / 96, FW_SEMIBOLD);
        SetPropW(frame, w!("GG.HeroFont"), hero_font);
        SetPropW(frame, w!("GG.LabelFont"), label_font);
        for h in buttons.into_iter().chain([
            edit, search, status, plus, overflow, star, search_go, customize,
        ]) {
            SendMessageW(h, WM_SETFONT, label_font as usize, 0);
        }
        for (control, cue) in [
            (edit, w!("Введите адрес или запрос")),
            (search, w!("Найти в интернете")),
        ] {
            SendMessageW(control, EM_SETLIMITTEXT, crate::MAX_URL, 0);
            if SendMessageW(control, EM_SETCUEBANNER, 1, cue as isize) == 0 {
                SetWindowSubclass(control, Some(edit_cue), 1, cue as usize);
            }
            SendMessageW(control, EM_SETMARGINS, 3, 0);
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
        for (control, label) in [
            (plus, w!("Новая вкладка (Ctrl+T)")),
            (overflow, w!("Все вкладки")),
            (buttons[0], w!("Начальная страница (Alt+Home)")),
            (buttons[1], w!("Назад (Alt+←)")),
            (buttons[2], w!("Вперёд (Alt+→)")),
            (buttons[3], w!("Обновить (F5)")),
            (buttons[4], w!("Перейти (Enter)")),
            (buttons[5], w!("Меню браузера")),
            (star, w!("Добавить в закладки (Ctrl+D)")),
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
        for &h in buttons.iter().chain([&star, &plus]) {
            ShowWindow(h, SW_SHOW);
        }
        let ui = Self {
            settings,
            grid: Default::default(),
            scroll,
            extra_tiles: Vec::new(),
            strip: Default::default(),
            frame,
            edit,
            search,
            page,
            status,
            plus,
            overflow,
            star,
            search_go,
            customize,
            buttons,
            font: label_font,
            hero_font,
            dpi,
        };
        ui.apply_theme();
        Ok(ui)
    }

    fn scale(&self, n: i32) -> i32 {
        n * self.dpi / 96
    }

    pub unsafe fn apply_theme(&self) {
        let dark = (THEME.get() != Theme::Light) as i32;
        let p = Palette::current();
        for (attribute, value) in [
            (DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32),
            (DWMWA_CAPTION_COLOR, p.rail),
            (DWMWA_TEXT_COLOR, p.ink),
        ] {
            DwmSetWindowAttribute(
                self.frame,
                attribute as u32,
                (&value as *const u32).cast(),
                4,
            );
        }
        RedrawWindow(
            self.frame,
            null(),
            null_mut(),
            RDW_INVALIDATE | RDW_ALLCHILDREN,
        );
    }

    pub unsafe fn start_page(&self, home: bool) {
        let dial = home && self.settings.home == Home::Dial;
        if !dial {
            self.hide_grid();
        }
        if dial && wallpaper::active() {
            SetPropW(self.frame, w!("GG.DialWallpaper"), 1usize as _);
        } else {
            RemovePropW(self.frame, w!("GG.DialWallpaper"));
        }
        for hwnd in [self.search, self.search_go, self.customize] {
            ShowWindow(hwnd, if dial { SW_SHOW } else { SW_HIDE });
        }
        EnableWindow(self.star, (!home) as i32);
        InvalidateRect(self.frame, null(), 0);
    }

    pub unsafe fn reload_settings(&mut self) {
        self.settings = options::load();
        options::apply(&self.settings);
    }
    pub unsafe fn layout_tabs(&self) {
        let mut r = RECT::default();
        GetClientRect(self.frame, &mut r);
        if r.right > 0 {
            self.strip.layout(self, r.right);
        }
    }
    pub unsafe fn layout(&self) {
        let s = |n| self.scale(n);
        let mut rect = RECT::default();
        GetClientRect(self.frame, &mut rect);
        let (w, h) = (rect.right, rect.bottom);
        if w == 0 || h == 0 {
            return;
        }

        self.strip.layout(self, w);
        let place = |wnd, x, y, width, height| MoveWindow(wnd, x, y, width, height, 1);
        for (i, x) in [110, 8, 42, 76].into_iter().enumerate() {
            place(self.buttons[i], s(x), s(51), s(32), s(32));
        }
        place(self.edit, s(158), s(56), (w - s(276)).max(s(24)), s(24));
        place(self.buttons[GO - 1], w - s(116), s(53), s(29), s(29));
        place(self.star, w - s(84), s(53), s(29), s(29));
        place(self.buttons[MENU - 1], w - s(40), s(51), s(32), s(32));

        if GetWindowLongW(self.search, GWL_STYLE) as u32 & WS_VISIBLE != 0 {
            let search_width = (w - s(70)).min(s(618));
            let left = (w - search_width) / 2;
            let body = h - s(TOP);
            let compact = body < s(300) || wallpaper::active();
            let y = s(TOP)
                + if compact {
                    s(23)
                } else {
                    (body / 3).clamp(s(87), s(182))
                };
            place(
                self.search,
                left + s(44),
                y + s(12),
                search_width - s(99),
                s(24),
            );
            place(
                self.search_go,
                left + search_width - s(45),
                y + s(7),
                s(38),
                s(34),
            );
            let grid_width = (w - s(68)).min(s(782));
            let grid_y = y + if compact { s(65) } else { s(95) };
            self.layout_grid(
                (w - grid_width) / 2,
                grid_y,
                grid_width,
                (h - grid_y - s(33)).max(1),
            );
            place(self.customize, w - s(128), h - s(31), s(113), s(25));
        }
        let footer = if GetWindowLongW(self.status, GWL_STYLE) as u32 & WS_VISIBLE != 0 {
            s(25)
        } else {
            0
        };
        place(self.page, 0, s(TOP), w, (h - s(TOP) - footer).max(1));
        place(
            self.status,
            s(15),
            h - s(23),
            (w - s(151)).max(s(30)),
            s(21),
        );
        InvalidateRect(self.frame, null(), 0);
    }

    pub fn tab_label(&self, i: usize, label: &str, insert: bool) {
        self.strip.label(i, label, insert);
    }
    pub unsafe fn focused_tab(&self) -> Option<usize> {
        tabs::index(GetFocus())
    }
    pub fn tab_removed(&self, index: usize) {
        self.strip.remove(index);
    }
    pub fn tab_selected(&self, index: usize) {
        self.strip.select(index);
    }
    pub fn tab_moved(&self, from: usize, to: usize) {
        self.strip.move_tab(from, to);
    }

    pub unsafe fn address_focus(&self) {
        SetFocus(self.edit);
        SendMessageW(self.edit, EM_SETSEL, 0, -1);
    }
    pub unsafe fn tab_menu(&self) {
        self.strip.menu(self);
    }
    pub unsafe fn customize(&self) {
        let menu = CreatePopupMenu();
        for (id, label) in [
            (WALLPAPER, w!("Выбрать фоновое изображение…")),
            (CLEAR_WALLPAPER, w!("Вернуть фон темы")),
            (LIGHT, w!("Светлая тема")),
            (DARK, w!("Тёмная тема")),
            (PIRATE, w!("Пиратский трактир")),
        ] {
            AppendMenuW(menu, MF_STRING, id, label);
        }
        let id = popup(self.frame, self.customize, menu);
        if id != 0 {
            PostMessageW(self.frame, ACTION, id, 0);
        }
    }

    pub unsafe fn menu(&self, points: i32) {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING, options::OPTIONS, w!("Настройки…"));
        {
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
                        (WALLPAPER, "Выбрать фоновое изображение…"),
                        (CLEAR_WALLPAPER, "Вернуть фон темы"),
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
        GetWindowRect(self.buttons[MENU - 1], &mut r);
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
