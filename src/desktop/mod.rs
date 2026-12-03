//! All window handles and GDI calls stay on the UI thread. The callback only paints
//! or posts value-only events. Navigation state is owned by the outer message loop.
#![allow(unsafe_op_in_unsafe_fn)]
mod context;
mod pirate;
mod reader;
use gg_browser::{
    address,
    document::{self, Document, Style},
    history::{HOME, History, Navigation},
    network,
};
use std::{
    cell::Cell,
    ffi::c_void,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::mpsc,
    time::Instant,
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

const BRAND: usize = 1;
const BACK: usize = 2;
const FORWARD: usize = 3;
const RELOAD: usize = 4;
const GO: usize = 5;
const MENU: usize = 6;
const DARK: usize = 10;
const LARGER: usize = 11;
const SMALLER: usize = 12;
const RESET: usize = 13;
const PIRATE: usize = 14;
const LIGHT: usize = 15;
const NEW_TAB: usize = 16;
const CLOSE_TAB: usize = 17;
const SEARCH: usize = 18;
const SWITCH: u32 = WM_APP + 5;
const BACKGROUND: u32 = WM_APP + 6;
const CONTEXT: u32 = WM_APP + 7;
const TABS_ID: usize = 19;
const JS_RESULT: u32 = WM_APP + 8;
const BANNER: usize = 21;
const QUERY_ID: usize = 20;
const ACTION: u32 = WM_APP + 1;
const LINK: u32 = WM_APP + 2;
const LAYOUT: u32 = WM_APP + 3;
const LOADED: u32 = WM_APP + 4;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | g << 8 | b << 16
}

#[derive(Clone, Copy)]
struct Palette {
    rail: u32,
    paper: u32,
    ink: u32,
    muted: u32,
    accent: u32,
    link: u32,
}
thread_local! { static THEME: Cell<Theme> = const { Cell::new(Theme::Pirate) }; }
#[derive(Clone, Copy, PartialEq)]
enum Theme {
    Pirate,
    Dark,
    Light,
}
impl Palette {
    fn current() -> Self {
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
fn preferences() -> (Theme, i32) {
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
fn save_preferences(points: i32) -> std::io::Result<()> {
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

unsafe fn title(hwnd: HWND, text: &str) {
    SetWindowTextW(hwnd, wide(text).as_ptr());
}
unsafe fn value(hwnd: HWND) -> String {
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

    let brand = id == BRAND || id == GO;
    let bg = if brand {
        p.accent
    } else if item.itemState & ODS_SELECTED != 0 {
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
    } else {
        let text = wide(&value(item.hwndItem));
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
        WM_SIZE => {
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
            let bg = if msg == WM_CTLCOLOREDIT {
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
            if header.code == reader::EN_LINK {
                let notice = &*(lp as *const reader::LinkNotice);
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

struct Controls {
    frame: HWND,
    edit: HWND,
    page: HWND,
    status: HWND,
    banner: HWND,
    tabs: HWND,
    plus: HWND,
    close: HWND,
    query: HWND,
    submit: HWND,
    buttons: [HWND; 6],
    font: HFONT,
    dpi: i32,
}

impl Controls {
    unsafe fn new() -> Result<Self, String> {
        SetProcessDPIAware();
        let instance = GetModuleHandleW(null());
        if LoadLibraryW(w!("Msftedit.dll")).is_null() {
            return Err("Не удалось загрузить Windows Rich Edit".into());
        }
        let class = w!("GGReaderWindow");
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
        let banner = child(
            w!("STATIC"),
            "Пиратский трактир — Каюта капитана",
            13,
            BANNER,
        );
        let query = child(w!("EDIT"), "", WS_TABSTOP | ES_AUTOHSCROLL as u32, QUERY_ID);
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
            "Обновить",
            "Открыть",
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
            w!("RICHEDIT50W"),
            "",
            (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | ES_NOHIDESEL) as u32
                | WS_VSCROLL
                | WS_TABSTOP,
            8,
        );
        let status = child(w!("STATIC"), "", 0, 9);
        if [edit, page, status, tabs, plus, close, query, submit, banner]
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
        for h in buttons
            .into_iter()
            .chain([edit, status, tabs, plus, close, query, submit])
        {
            SendMessageW(h, WM_SETFONT, font as usize, 0);
        }
        SendMessageW(edit, EM_SETLIMITTEXT, gg_browser::MAX_URL, 0);
        SendMessageW(edit, EM_SETCUEBANNER, 1, w!("Введите адрес сайта") as isize);
        SendMessageW(edit, EM_SETMARGINS, 3, 8 | (8 << 16));
        reader::init(page);
        SendMessageW(query, EM_SETLIMITTEXT, 2048, 0);
        for h in [edit, page, query] {
            context::install(h, frame)?;
        }
        ShowWindow(banner, SW_HIDE);
        ShowWindow(query, SW_HIDE);
        ShowWindow(submit, SW_HIDE);
        Ok(Self {
            frame,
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

    unsafe fn layout(&self) {
        let s = |n: i32| n * self.dpi / 96;
        let mut r = RECT::default();
        GetClientRect(self.frame, &mut r);
        let (w, h) = (r.right, r.bottom);
        let place = |wnd, x, y, width, height| MoveWindow(wnd, x, y, width, height, 1);
        for (i, (x, width)) in [(12, 44), (64, 32), (98, 32), (132, 78)]
            .into_iter()
            .enumerate()
        {
            place(self.buttons[i], s(x), s(10), s(width), s(34));
        }
        place(self.edit, s(224), s(15), (w - s(384)).max(s(40)), s(24));
        place(self.buttons[4], w - s(148), s(10), s(86), s(34));
        place(self.buttons[5], w - s(58), s(10), s(48), s(34));
        let tab_width = s(145);
        let count = SendMessageW(self.tabs, TCM_GETITEMCOUNT, 0, 0) as i32;
        let width = (count.saturating_mul(tab_width) + s(6)).min(w - s(110));
        SendMessageW(
            self.tabs,
            TCM_SETITEMSIZE,
            0,
            (tab_width | (s(23) << 16)) as isize,
        );
        place(self.tabs, s(12), s(52), width, s(28));
        place(self.plus, width + s(18), s(51), s(34), s(28));
        place(self.close, width + s(56), s(51), s(34), s(28));
        let search = GetWindowLongW(self.query, GWL_STYLE) as u32 & WS_VISIBLE != 0;
        let hero = GetWindowLongW(self.banner, GWL_STYLE) as u32 & WS_VISIBLE != 0;
        let top = if hero {
            let m = ((w - s(890)) / 2).max(s(16));
            place(self.banner, m, s(90), w - 2 * m, s(96));
            194
        } else if search {
            124
        } else {
            84
        };
        if search {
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
        SendMessageW(self.page, EM_SETRECT, 0, &rc as *const _ as isize);
        place(self.status, s(17), h - s(25), w - s(34), s(24));
    }

    unsafe fn address_focus(&self) {
        SetFocus(self.edit);
        reader::select(self.edit, 0, -1);
    }

    unsafe fn menu(&self, points: i32) {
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

fn home() -> Document {
    document::html(
        if THEME.get() == Theme::Pirate {
            r#"<title>Начальная страница</title><p>Введите адрес сайта или откройте новую вкладку.</p><h2>Порты захода</h2><p><a href="https://www.google.com/">Google</a> · <a href="https://ya.ru/">Яндекс</a> · <a href="https://ru.wikipedia.org/">Википедия</a></p>"#
        } else {
            r#"<title>Начальная страница</title><h1>GG Browser</h1>
        <p>Введите адрес в строку сверху или выберите сайт для чтения.</p>
        <h2>Открыть сайт</h2>
        <p><a href="https://ru.wikipedia.org/wiki/Заглавная_страница">Википедия</a></p>
        <p><a href="https://doc.rust-lang.org/book/">The Rust Programming Language</a></p>
        <p><a href="https://news.ycombinator.com/">Hacker News</a></p>
        <h2>Управление</h2><p>Ctrl + L — адресная строка. Alt + ← и Alt + → — история.
        В меню «Вид» можно изменить тему и размер текста.</p>"#
        },
        &address("example.org").unwrap(),
    )
}

type Load = (
    usize,
    Navigation,
    String,
    std::time::Duration,
    Result<network::Page, String>,
);
type ScriptResult = (
    usize,
    u64,
    Option<String>,
    gg_browser::javascript::Session,
    Result<gg_browser::javascript::Snapshot, String>,
);
struct Tab {
    session: Option<gg_browser::javascript::Session>,
    script_busy: bool,
    generation: u64,
    id: usize,
    doc: Document,
    history: History,
    busy: bool,
    status: String,
    query: String,
    address_draft: String,
    scroll: POINT,
}
impl Tab {
    fn new(id: usize) -> Self {
        Self {
            id,
            session: None,
            script_busy: false,
            generation: 0,
            doc: home(),
            history: History::default(),
            busy: false,
            status: "Начальная страница".into(),
            query: String::new(),
            address_draft: HOME.to_owned(),
            scroll: POINT::default(),
        }
    }
    fn discard_scripts(&mut self) {
        self.session = None;
        self.script_busy = false;
        self.generation += 1;
    }

    fn label(&self) -> &str {
        if self.doc.title.is_empty() {
            self.history.current()
        } else {
            &self.doc.title
        }
    }
}
struct Browser {
    ui: Controls,
    tabs: Vec<Tab>,
    active: usize,
    next_id: usize,
    pending: std::collections::VecDeque<(usize, Navigation, url::Url)>,
    in_flight: usize,
    client: ureq::Agent,
    sender: mpsc::Sender<Load>,
    scripts: mpsc::Sender<ScriptResult>,
    points: i32,
    selected_link: Option<usize>,
}
impl Browser {
    unsafe fn update_label(&self, index: usize, insert: bool) {
        let tab = &self.tabs[index];
        let label: String = tab.label().chars().take(32).collect();
        let mut name = wide(&label);
        let item = TCITEMW {
            mask: TCIF_TEXT,
            pszText: name.as_mut_ptr(),
            ..Default::default()
        };
        SendMessageW(
            self.ui.tabs,
            if insert {
                TCM_INSERTITEMW
            } else {
                TCM_SETITEMW
            },
            index,
            &item as *const _ as isize,
        );
    }
    unsafe fn create_tab(&mut self, background: bool) -> usize {
        let index = self.tabs.len();
        self.tabs.push(Tab::new(self.next_id));
        self.next_id += 1;
        self.update_label(index, true);
        self.ui.layout();
        if !background {
            self.switch(index);
            self.ui.address_focus();
        }
        index
    }
    unsafe fn switch(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        self.tabs[self.active].address_draft = value(self.ui.edit);
        self.tabs[self.active].query = value(self.ui.query);
        SendMessageW(
            self.ui.page,
            WM_USER + 221,
            0,
            &mut self.tabs[self.active].scroll as *mut _ as isize,
        );
        self.active = index;
        self.display();
    }
    unsafe fn close_tab(&mut self) {
        if self.tabs.len() == 1 {
            self.create_tab(true);
        }
        let closed = self.tabs.remove(self.active);
        KillTimer(self.ui.frame, closed.id + 1);
        self.pending.retain(|(id, _, _)| *id != closed.id);
        SendMessageW(self.ui.tabs, TCM_DELETEITEM, self.active, 0);
        self.active = self.active.min(self.tabs.len() - 1);
        self.display();
    }
    unsafe fn display(&mut self) {
        let tab = &self.tabs[self.active];
        ShowWindow(
            self.ui.banner,
            if THEME.get() == Theme::Pirate && tab.history.current() == HOME {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
        SendMessageW(self.ui.tabs, TCM_SETCURSEL, self.active, 0);
        title(self.ui.query, &tab.query);
        let visible = if let Some(f) = &tab.doc.search {
            SendMessageW(
                self.ui.query,
                EM_SETCUEBANNER,
                1,
                wide(&f.label).as_ptr() as isize,
            );
            SW_SHOW
        } else {
            SW_HIDE
        };
        ShowWindow(self.ui.query, visible);
        ShowWindow(self.ui.submit, visible);
        self.ui.layout();
        reader::render(
            self.ui.page,
            &tab.doc,
            Palette::current(),
            self.points,
            false,
        );
        title(self.ui.edit, &tab.address_draft);
        title(
            self.ui.frame,
            &format!(
                "{} — GG Browser",
                if tab.doc.title.is_empty() {
                    tab.history.current()
                } else {
                    &tab.doc.title
                }
            ),
        );
        title(self.ui.status, &tab.status);
        SendMessageW(
            self.ui.page,
            WM_USER + 222,
            0,
            &tab.scroll as *const _ as isize,
        );
        self.selected_link = None;
        self.navigation_controls();
    }

    unsafe fn navigation_controls(&self) {
        for (id, active) in [
            (
                BACK,
                self.tabs[self.active]
                    .history
                    .target(Navigation::Back)
                    .is_some(),
            ),
            (
                FORWARD,
                self.tabs[self.active]
                    .history
                    .target(Navigation::Forward)
                    .is_some(),
            ),
            (GO, true),
            (RELOAD, true),
            (BRAND, true),
        ] {
            EnableWindow(
                self.ui.buttons[id - 1],
                (!self.tabs[self.active].busy && active) as i32,
            );
        }
    }

    unsafe fn navigate(&mut self, action: Navigation, input: String) {
        self.navigate_at(self.active, action, input);
    }
    unsafe fn navigate_at(&mut self, index: usize, action: Navigation, input: String) {
        let tab = &mut self.tabs[index];
        let tab_id = tab.id;
        if tab.busy {
            return;
        }
        if input.trim() == HOME {
            KillTimer(self.ui.frame, tab.id + 1);
            tab.history.commit(action, HOME.to_owned());
            tab.discard_scripts();
            tab.doc = home();
            tab.address_draft = HOME.to_owned();
            tab.status = "Начальная страница".into();
            tab.scroll = POINT::default();
            tab.query.clear();
            self.update_label(index, false);
            if index == self.active {
                self.display();
            }
            return;
        }
        let url = match address(&input) {
            Ok(url) => url,
            Err(e) => {
                title(self.ui.status, &e);
                self.ui.address_focus();
                return;
            }
        };
        KillTimer(self.ui.frame, tab.id + 1);
        tab.address_draft = url.to_string();
        tab.discard_scripts();
        tab.busy = true;
        tab.status = format!("Загрузка · {}", url.host_str().unwrap_or_default());
        if index == self.active {
            title(self.ui.status, &tab.status);
            self.navigation_controls();
        }
        self.pending.push_back((tab_id, action, url));
        self.start_loads();
    }
    unsafe fn start_loads(&mut self) {
        while self.in_flight < 3 {
            let Some((tab_id, action, url)) = self.pending.pop_front() else {
                break;
            };
            self.in_flight += 1;
            let (client, tx, window) = (
                self.client.clone(),
                self.sender.clone(),
                self.ui.frame as usize,
            );
            std::thread::spawn(move || {
                let now = Instant::now();
                let original = url.to_string();
                let result = network::fetch(&client, url);
                if tx
                    .send((tab_id, action, original, now.elapsed(), result))
                    .is_ok()
                {
                    PostMessageW(window as HWND, LOADED, 0, 0);
                }
            });
        }
    }

    unsafe fn loaded(&mut self, (id, action, original, elapsed, result): Load) {
        self.in_flight -= 1;
        self.start_loads();
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        let tab = &mut self.tabs[index];
        tab.busy = false;
        let (dest, status) = match result {
            Ok(page) => {
                tab.session = page.session;
                Self::schedule_timer(self.ui.frame, tab);
                tab.doc = page.document;
                if tab.doc.text.is_empty() {
                    tab.doc.text = "На странице нет текста для чтения. Сайт может использовать неподдерживаемые возможности движка.".into();
                }
                let note = if tab.doc.truncated {
                    " · Достигнут предел отображения"
                } else {
                    ""
                };
                (
                    page.location.to_string(),
                    format!(
                        "{} байт  ·  {} мс{note}{}",
                        page.bytes,
                        elapsed.as_millis(),
                        if page.scripts.is_empty() {
                            String::new()
                        } else {
                            format!("  ·  {}", page.scripts)
                        }
                    ),
                )
            }
            Err(error) => {
                tab.doc = document::plain(&format!("Не удалось открыть страницу\n\n{error}"));
                tab.doc.title = "Ошибка загрузки".into();
                (original, "Для повторной загрузки нажмите F5".into())
            }
        };
        tab.address_draft = dest.clone();
        tab.history.commit(action, dest);
        tab.status = status;
        tab.scroll = POINT::default();
        tab.query = tab
            .doc
            .search
            .as_ref()
            .map(|f| f.initial.clone())
            .unwrap_or_default();
        self.update_label(index, false);
        if self.active == index {
            self.display();
            SetFocus(self.ui.page);
        }
    }

    unsafe fn action(&mut self, id: usize) {
        match id {
            BRAND => self.navigate(Navigation::Visit, HOME.to_owned()),
            GO => self.navigate(Navigation::Visit, value(self.ui.edit)),
            BACK | FORWARD | RELOAD => {
                let action = match id {
                    BACK => Navigation::Back,
                    FORWARD => Navigation::Forward,
                    _ => Navigation::Reload,
                };
                if let Some(url) = self.tabs[self.active].history.target(action) {
                    self.navigate(action, url.to_owned());
                }
            }
            SEARCH => {
                if let Some(f) = &self.tabs[self.active].doc.search {
                    match f.submit(&value(self.ui.query)) {
                        Ok(u) => self.navigate(Navigation::Visit, u.into()),
                        Err(e) => title(self.ui.status, &e),
                    }
                }
            }
            NEW_TAB => {
                self.create_tab(false);
            }
            CLOSE_TAB => self.close_tab(),
            MENU => self.ui.menu(self.points),
            DARK | PIRATE | LIGHT | SMALLER | LARGER | RESET => {
                match id {
                    DARK => THEME.set(Theme::Dark),
                    PIRATE => THEME.set(Theme::Pirate),
                    LIGHT => THEME.set(Theme::Light),
                    RESET => self.points = 13,
                    _ => {
                        self.points =
                            (self.points + if id == SMALLER { -1 } else { 1 }).clamp(9, 24)
                    }
                }
                if matches!(id, DARK | PIRATE | LIGHT) {
                    title(
                        self.ui.buttons[0],
                        if THEME.get() == Theme::Pirate {
                            "☠"
                        } else {
                            "GG"
                        },
                    );
                    for tab in &mut self.tabs {
                        if tab.history.current() == HOME {
                            tab.discard_scripts();
                            tab.doc = home();
                        }
                    }
                }
                ShowWindow(
                    self.ui.banner,
                    if THEME.get() == Theme::Pirate
                        && self.tabs[self.active].history.current() == HOME
                    {
                        SW_SHOW
                    } else {
                        SW_HIDE
                    },
                );
                self.ui.layout();
                InvalidateRect(self.ui.tabs, null(), 1);
                if save_preferences(self.points).is_err() {
                    title(self.ui.status, "Не удалось сохранить оформление");
                }
                reader::render(
                    self.ui.page,
                    &self.tabs[self.active].doc,
                    Palette::current(),
                    self.points,
                    true,
                );
                self.selected_link = None;
                InvalidateRect(self.ui.frame, null(), 1);
                for hwnd in self.ui.buttons.into_iter().chain([
                    self.ui.status,
                    self.ui.edit,
                    self.ui.plus,
                    self.ui.close,
                    self.ui.query,
                    self.ui.submit,
                ]) {
                    InvalidateRect(hwnd, null(), 1);
                }
            }
            _ => {}
        }
    }

    unsafe fn open_link(&mut self, pos: i32) {
        let tab = &mut self.tabs[self.active];
        if tab.busy || tab.script_busy {
            return;
        }
        if let Some((key, target)) = tab.doc.spans.iter().find_map(|s| match &s.style {
            Style::Action(key, url) if s.start <= pos && pos < s.end => {
                Some((*key, url.as_ref().map(ToString::to_string)))
            }
            _ => None,
        }) && tab.session.is_some()
        {
            self.script_event(self.active, Some(key), target);
            return;
        }
        if let Some((url, ..)) = self.link_at(pos) {
            self.navigate(Navigation::Visit, url);
        }
    }

    unsafe fn schedule_timer(frame: HWND, tab: &Tab) {
        if let Some(ms) = tab.session.as_ref().and_then(|s| s.next_ms) {
            SetTimer(
                frame,
                tab.id + 1,
                ms.clamp(32, i32::MAX as u64) as u32,
                None,
            );
        }
    }

    unsafe fn script_event(&mut self, index: usize, key: Option<usize>, target: Option<String>) {
        let tab = &mut self.tabs[index];
        KillTimer(self.ui.frame, tab.id + 1);
        if let Some(mut session) = tab.session.take() {
            let tx = self.scripts.clone();
            let frame = self.ui.frame as usize;
            let id = tab.id;
            tab.script_busy = true;
            let generation = tab.generation;
            std::thread::spawn(move || {
                let result = match key {
                    Some(key) => session.click(key),
                    None => session.tick(),
                };
                if tx.send((id, generation, target, session, result)).is_ok() {
                    PostMessageW(frame as HWND, JS_RESULT, 0, 0);
                }
            });
        }
    }

    unsafe fn scripted(&mut self, (id, generation, target, session, result): ScriptResult) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        let tab = &mut self.tabs[index];
        if generation != tab.generation {
            return;
        }
        tab.script_busy = false;
        match result {
            Ok(snapshot) => {
                if snapshot.follow
                    && let Some(url) = target
                {
                    self.navigate_at(index, Navigation::Visit, url);
                    return;
                }
                let Ok(location) = address(tab.history.current()) else {
                    return;
                };
                tab.session = snapshot.live.then_some(session);
                Self::schedule_timer(self.ui.frame, tab);
                tab.status = snapshot.status();
                if !snapshot.changed {
                    if index == self.active {
                        title(self.ui.status, &tab.status);
                    }
                    return;
                }
                if index == self.active {
                    tab.address_draft = value(self.ui.edit);
                    tab.query = value(self.ui.query);
                    SendMessageW(
                        self.ui.page,
                        WM_USER + 221,
                        0,
                        &mut tab.scroll as *mut _ as isize,
                    );
                }
                tab.doc = snapshot.document(&location);
            }
            Err(e) => tab.status = format!("JS: {e}"),
        }
        self.update_label(index, false);
        if index == self.active {
            self.display();
        }
    }

    unsafe fn key(&mut self, msg: &MSG) -> bool {
        let key = msg.wParam as u16;
        let down = |k: u16| GetKeyState(k as i32) < 0;
        let focus = GetFocus();
        match key {
            0x41 if down(VK_CONTROL) && (focus == self.ui.edit || focus == self.ui.page) => {
                reader::select(focus, 0, -1)
            }
            0x54 if down(VK_CONTROL) => self.action(NEW_TAB),
            0x57 if down(VK_CONTROL) => self.action(CLOSE_TAB),
            0x30 | VK_NUMPAD0 if down(VK_CONTROL) => self.action(RESET),
            VK_TAB if down(VK_CONTROL) => {
                let n = self.tabs.len();
                self.switch((self.active + if down(VK_SHIFT) { n - 1 } else { 1 }) % n);
            }
            VK_RETURN if focus == self.ui.query => self.action(SEARCH),
            0x43 if down(VK_CONTROL) && focus == self.ui.page => {
                SendMessageW(focus, WM_COPY, 0, 0);
            }
            0x4c if down(VK_CONTROL) => self.ui.address_focus(),
            VK_RETURN if focus == self.ui.edit => self.action(GO),
            VK_RETURN if focus == self.ui.page && self.selected_link.is_some() => {
                self.open_link(self.tabs[self.active].doc.spans[self.selected_link.unwrap()].start);
            }
            VK_F5 => self.action(RELOAD),
            VK_LEFT if down(VK_MENU) => self.action(BACK),
            VK_RIGHT if down(VK_MENU) => self.action(FORWARD),
            VK_HOME if down(VK_MENU) => self.action(BRAND),
            VK_OEM_PLUS | VK_ADD if down(VK_CONTROL) => self.action(LARGER),
            VK_OEM_MINUS | VK_SUBTRACT if down(VK_CONTROL) => self.action(SMALLER),
            VK_TAB if focus == self.ui.page => {
                let prev = self.selected_link;
                let backwards = down(VK_SHIFT);
                let mut links = self.tabs[self.active]
                    .doc
                    .spans
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| matches!(s.style, Style::Link(_) | Style::Action(..)));
                let next = if backwards {
                    links.rfind(|(i, _)| prev.is_none_or(|p| *i < p))
                } else {
                    links.find(|(i, _)| prev.is_none_or(|p| *i > p))
                };
                if let Some((i, s)) = next {
                    self.selected_link = Some(i);
                    reader::select(self.ui.page, s.start, s.end);
                    SendMessageW(self.ui.page, EM_SCROLLCARET, 0, 0);
                } else {
                    self.selected_link = None;
                    return false;
                }
            }
            _ => return false,
        }
        true
    }
}

pub fn run() {
    unsafe {
        let (dark, points) = preferences();
        THEME.set(dark);
        let ui = match Controls::new() {
            Ok(ui) => ui,
            Err(e) => {
                MessageBoxW(
                    null_mut(),
                    wide(&e).as_ptr(),
                    w!("GG Browser"),
                    MB_ICONERROR,
                );
                return;
            }
        };
        let (sender, rx) = mpsc::channel();
        let (scripts, script_rx) = mpsc::channel();
        let mut browser = Browser {
            ui,
            tabs: vec![Tab::new(0)],
            active: 0,
            next_id: 1,
            pending: Default::default(),
            in_flight: 0,
            client: network::agent(),
            sender,
            scripts,
            points,
            selected_link: None,
        };
        browser.ui.layout();
        browser.update_label(0, true);
        browser.display();
        ShowWindow(browser.ui.frame, SW_SHOW);
        browser.ui.address_focus();
        if let Some(input) = std::env::args().nth(1) {
            browser.navigate(Navigation::Visit, input);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            match msg.message {
                SWITCH => browser.switch(msg.wParam),
                CONTEXT => browser.context(msg.wParam as HWND, msg.lParam),
                BACKGROUND => browser.link_in_tab(msg.wParam as i32),
                ACTION => browser.action(msg.wParam),
                LINK => browser.open_link(msg.wParam as i32),
                LAYOUT => browser.ui.layout(),
                WM_TIMER if msg.hwnd == browser.ui.frame => {
                    if let Some(index) = browser.tabs.iter().position(|tab| {
                        tab.id + 1 == msg.wParam && !tab.busy && tab.session.is_some()
                    }) {
                        browser.script_event(index, None, None);
                    }
                }
                JS_RESULT => {
                    if let Ok(result) = script_rx.try_recv() {
                        browser.scripted(result);
                    }
                }
                LOADED => {
                    if let Ok(result) = rx.try_recv() {
                        browser.loaded(result);
                    }
                }
                WM_KEYDOWN | WM_SYSKEYDOWN if browser.key(&msg) => {}
                _ => {
                    if IsDialogMessageW(browser.ui.frame, &msg) == 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
        }
        DeleteObject(browser.ui.font);
    }
}
