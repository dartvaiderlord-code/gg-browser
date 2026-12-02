//! All window handles and GDI calls stay on the UI thread. The callback only paints
//! or posts value-only events. Navigation state is owned by the outer message loop.
#![allow(unsafe_op_in_unsafe_fn)]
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
thread_local! { static NIGHT: Cell<bool> = const { Cell::new(false) }; }
impl Palette {
    fn current() -> Self {
        if NIGHT.get() {
            Self {
                rail: rgb(31, 38, 39),
                paper: rgb(22, 28, 29),
                ink: rgb(229, 236, 229),
                muted: rgb(153, 172, 168),
                accent: rgb(155, 223, 180),
                link: rgb(139, 219, 183),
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
fn preferences() -> (bool, i32) {
    let s = preference_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    let mut fields = s.split_whitespace();
    (
        fields.next() == Some("dark"),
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
        format!("{} {points}\n", if NIGHT.get() { "dark" } else { "light" }),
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
    let text = wide(&value(item.hwndItem));
    DrawTextW(
        dc,
        text.as_ptr(),
        -1,
        &mut rect,
        DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX,
    );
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
        let buttons = ["GG", "←", "→", "Обновить", "Открыть", "Вид"];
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
        if [edit, page, status]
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
        for h in buttons.into_iter().chain([edit, status]) {
            SendMessageW(h, WM_SETFONT, font as usize, 0);
        }
        SendMessageW(edit, EM_SETLIMITTEXT, gg_browser::MAX_URL, 0);
        SendMessageW(edit, EM_SETCUEBANNER, 1, w!("Введите адрес сайта") as isize);
        SendMessageW(edit, EM_SETMARGINS, 3, 8 | (8 << 16));
        reader::init(page);
        Ok(Self {
            frame,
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
        let ph = (h - s(84)).max(1);
        place(self.page, 0, s(54), w, ph);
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
                DARK,
                "Тёмная тема",
                if NIGHT.get() { MF_CHECKED } else { 0 },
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
        r#"<title>Начальная страница</title><h1>GG Browser</h1>
        <p>Введите адрес в строку сверху или выберите сайт для чтения.</p>
        <h2>Открыть сайт</h2>
        <p><a href="https://ru.wikipedia.org/wiki/Заглавная_страница">Википедия</a></p>
        <p><a href="https://doc.rust-lang.org/book/">The Rust Programming Language</a></p>
        <p><a href="https://news.ycombinator.com/">Hacker News</a></p>
        <h2>Управление</h2><p>Ctrl + L — адресная строка. Alt + ← и Alt + → — история.
        В меню «Вид» можно изменить тему и размер текста.</p>"#,
        &address("example.org").unwrap(),
    )
}

type Load = (
    Navigation,
    String,
    std::time::Duration,
    Result<network::Page, String>,
);
struct Browser {
    ui: Controls,
    doc: Document,
    history: History,
    client: ureq::Agent,
    sender: mpsc::Sender<Load>,
    busy: bool,
    points: i32,
    selected_link: Option<usize>,
}

impl Browser {
    unsafe fn display(&mut self, status: &str) {
        reader::render(
            self.ui.page,
            &self.doc,
            Palette::current(),
            self.points,
            false,
        );
        title(self.ui.edit, self.history.current());
        title(
            self.ui.frame,
            &format!(
                "{} — GG Browser",
                if self.doc.title.is_empty() {
                    self.history.current()
                } else {
                    &self.doc.title
                }
            ),
        );
        title(self.ui.status, status);
        self.selected_link = None;
        self.navigation_controls();
    }

    unsafe fn navigation_controls(&self) {
        for (id, active) in [
            (BACK, self.history.target(Navigation::Back).is_some()),
            (FORWARD, self.history.target(Navigation::Forward).is_some()),
            (GO, true),
            (RELOAD, true),
            (BRAND, true),
        ] {
            EnableWindow(self.ui.buttons[id - 1], (!self.busy && active) as i32);
        }
    }

    unsafe fn navigate(&mut self, action: Navigation, input: String) {
        if self.busy {
            return;
        }
        if input.trim() == HOME {
            self.history.commit(action, HOME.to_owned());
            self.doc = home();
            self.display("Начальная страница");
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
        self.busy = true;
        self.navigation_controls();
        title(
            self.ui.status,
            &format!("Загрузка · {}", url.host_str().unwrap_or_default()),
        );
        let (client, tx, window) = (
            self.client.clone(),
            self.sender.clone(),
            self.ui.frame as usize,
        );
        std::thread::spawn(move || {
            let now = Instant::now();
            let original = url.to_string();
            let result = network::fetch(&client, url);
            if tx.send((action, original, now.elapsed(), result)).is_ok() {
                PostMessageW(window as HWND, LOADED, 0, 0);
            }
        });
    }

    unsafe fn loaded(&mut self, (action, original, elapsed, result): Load) {
        self.busy = false;
        let (dest, status) = match result {
            Ok(page) => {
                self.doc = page.document;
                if self.doc.text.is_empty() {
                    self.doc.text = "На странице нет текста для чтения. Возможно, для её отображения нужен JavaScript.".into();
                }
                let note = if self.doc.truncated {
                    " · Достигнут предел отображения"
                } else {
                    ""
                };
                (
                    page.location.to_string(),
                    format!("{} байт  ·  {} мс{note}", page.bytes, elapsed.as_millis()),
                )
            }
            Err(error) => {
                self.doc = document::plain(&format!("Не удалось открыть страницу\n\n{error}"));
                self.doc.title = "Ошибка загрузки".into();
                (original, "Для повторной загрузки нажмите F5".into())
            }
        };
        self.history.commit(action, dest);
        self.display(&status);
        SetFocus(self.ui.page);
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
                if let Some(url) = self.history.target(action) {
                    self.navigate(action, url.to_owned());
                }
            }
            MENU => self.ui.menu(self.points),
            DARK | SMALLER | LARGER => {
                if id == DARK {
                    NIGHT.set(!NIGHT.get());
                } else {
                    self.points = (self.points + if id == SMALLER { -1 } else { 1 }).clamp(9, 24);
                }
                if save_preferences(self.points).is_err() {
                    title(self.ui.status, "Не удалось сохранить оформление");
                }
                reader::render(
                    self.ui.page,
                    &self.doc,
                    Palette::current(),
                    self.points,
                    true,
                );
                self.selected_link = None;
                InvalidateRect(self.ui.frame, null(), 1);
                for hwnd in self
                    .ui
                    .buttons
                    .into_iter()
                    .chain([self.ui.status, self.ui.edit])
                {
                    InvalidateRect(hwnd, null(), 1);
                }
            }
            _ => {}
        }
    }

    unsafe fn open_link(&mut self, pos: i32) {
        if let Some(url) = self.doc.spans.iter().find_map(|s| match &s.style {
            Style::Link(u) if s.start <= pos && pos < s.end => Some(u.to_string()),
            _ => None,
        }) {
            self.navigate(Navigation::Visit, url);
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
            0x4c if down(VK_CONTROL) => self.ui.address_focus(),
            VK_RETURN if focus == self.ui.edit => self.action(GO),
            VK_RETURN if focus == self.ui.page && self.selected_link.is_some() => {
                self.open_link(self.doc.spans[self.selected_link.unwrap()].start);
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
                let mut links = self
                    .doc
                    .spans
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| matches!(s.style, Style::Link(_)));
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
        NIGHT.set(dark);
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
        let mut browser = Browser {
            ui,
            doc: home(),
            history: History::default(),
            client: network::agent(),
            sender,
            busy: false,
            points,
            selected_link: None,
        };
        browser.ui.layout();
        browser.display("Начальная страница");
        ShowWindow(browser.ui.frame, SW_SHOW);
        browser.ui.address_focus();
        if let Some(input) = std::env::args().nth(1) {
            browser.navigate(Navigation::Visit, input);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            match msg.message {
                ACTION => browser.action(msg.wParam),
                LINK => browser.open_link(msg.wParam as i32),
                LAYOUT => browser.ui.layout(),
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
