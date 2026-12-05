//! Prefs in a native browser tab, and the dialog for adding a shortcut.
use super::*;
use crate::settings::{Home, Search, Settings, Shortcut};
pub const OPTIONS: usize = 60;
pub const OPTIONS_CHANGED: u32 = WM_APP + 40;
pub const DIAL_BASE: usize = 1024;
const HOME_CHOICE: i32 = 101;
const SITE: i32 = 102;
const ENGINE: i32 = 103;
const ADS: i32 = 104;
const SUSPEND: i32 = 105;
pub const URL: &str = "gg://settings";
const TITLE: i32 = 106;
const CUSTOM: windows_sys::core::PCWSTR = w!("GG.Checked");
const THEME_LABEL: i32 = 114;
const THEME_CHOICE: i32 = 115;
const BG_CHOOSE: i32 = 116;
const BG_RESET: i32 = 117;
const HINT: i32 = 122;
const SCROLL: i32 = 123;
thread_local! {static WINDOW:Cell<HWND>=const{Cell::new(null_mut())};}
fn file() -> std::io::Result<PathBuf> {
    preference_file()
        .map(|p| p.with_file_name("browser.json"))
        .ok_or_else(|| std::io::Error::other("LOCALAPPDATA"))
}
pub(super) fn load() -> Settings {
    file().map(|p| Settings::read(&p)).unwrap_or_default()
}
pub(super) fn apply(settings: &Settings) {
    crate::adblock::ENABLED.store(settings.block_ads, std::sync::atomic::Ordering::Relaxed);
}
pub unsafe fn dialog_message(msg: &MSG) -> bool {
    let hwnd = WINDOW.get();
    if hwnd.is_null() || (hwnd != msg.hwnd && IsChild(hwnd, msg.hwnd) == 0) {
        return false;
    }
    if msg.message == WM_KEYDOWN && msg.wParam == VK_ESCAPE as usize {
        DestroyWindow(hwnd);
        return true;
    }
    if IsDialogMessageW(hwnd, msg) == 0 {
        TranslateMessage(msg);
        DispatchMessageW(msg);
    }
    true
}
pub fn remove_builtin(index: usize, expected: &Shortcut) -> std::io::Result<()> {
    let path = file()?;
    let mut settings = Settings::read(&path);
    let Some(link) = settings
        .shortcuts
        .get_mut(index)
        .filter(|link| *link == expected)
    else {
        return Ok(());
    };
    *link = Shortcut::default();
    settings.save(&path)?;
    notify_windows();
    Ok(())
}

pub fn notify_windows() {
    unsafe {
        let mut next = null_mut();
        loop {
            next = FindWindowExW(null_mut(), next, w!("GGWebWindow"), null());
            if next.is_null() {
                break;
            }
            PostMessageW(next, OPTIONS_CHANGED, 0, 0);
        }
    }
}

unsafe fn read_page(hwnd: HWND) -> Result<(), String> {
    let get = |id| GetDlgItem(hwnd, id);
    let selection = |id| SendMessageW(get(id), CB_GETCURSEL, 0, 0);
    let checked = |id| !GetPropW(get(id), CUSTOM).is_null();
    let path = file().map_err(|e| e.to_string())?;
    // The visible controls edit only these fields. Keep the latest saved shortcuts.
    let mut cfg = Settings::read(&path);
    cfg.home = match selection(HOME_CHOICE) {
        1 => Home::Blank,
        2 => Home::Site,
        _ => Home::Dial,
    };
    cfg.site = value(get(SITE));
    cfg.search = Search::ALL[selection(ENGINE).clamp(0, 3) as usize];
    cfg.block_ads = checked(ADS);
    cfg.suspend_tabs = checked(SUSPEND);
    cfg.validate()?;
    cfg.save(&path).map_err(|e| e.to_string())?;
    notify_windows();
    Ok(())
}

unsafe fn set_check(hwnd: HWND, checked: bool) {
    if checked {
        SetPropW(hwnd, CUSTOM, 1usize as _);
    } else {
        RemovePropW(hwnd, CUSTOM);
    }
    InvalidateRect(hwnd, null(), 0);
}

pub struct Page {
    hwnd: HWND,
    title_font: HFONT,
}
impl Drop for Page {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
            DeleteObject(self.title_font);
        }
    }
}
impl Page {
    pub unsafe fn new(ui: &Controls) -> Result<Self, String> {
        let instance = GetModuleHandleW(null());
        let class = w!("GGBrowserSettings");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(page_proc),
            hInstance: instance,
            lpszClassName: class,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class,
            w!("Настройки"),
            WS_CHILD | WS_CLIPCHILDREN,
            0,
            0,
            0,
            0,
            ui.frame,
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let title_font = font(ui.scale(30), FW_SEMIBOLD);
        let page = Self { hwnd, title_font };
        for (id, class, label, style) in [
            (TITLE, w!("STATIC"), "Настройки", 0),
            (107, w!("STATIC"), "Начальная страница", 0),
            (
                HOME_CHOICE,
                w!("COMBOBOX"),
                "",
                WS_TABSTOP | CBS_DROPDOWNLIST as u32,
            ),
            (108, w!("STATIC"), "Поисковик", 0),
            (
                ENGINE,
                w!("COMBOBOX"),
                "",
                WS_TABSTOP | CBS_DROPDOWNLIST as u32,
            ),
            (109, w!("STATIC"), "Адрес начальной страницы", 0),
            (
                SITE,
                w!("EDIT"),
                "",
                WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
            ),
            (
                ADS,
                w!("BUTTON"),
                "Блокировать известные рекламные сети",
                WS_TABSTOP | (BS_NOTIFY | BS_OWNERDRAW) as u32,
            ),
            (
                SUSPEND,
                w!("BUTTON"),
                "Приостанавливать фоновые вкладки без звука",
                WS_TABSTOP | (BS_NOTIFY | BS_OWNERDRAW) as u32,
            ),
            (THEME_LABEL, w!("STATIC"), "Тема браузера", 0),
            (
                THEME_CHOICE,
                w!("COMBOBOX"),
                "",
                WS_TABSTOP | CBS_DROPDOWNLIST as u32,
            ),
            (
                BG_CHOOSE,
                w!("BUTTON"),
                "Выбрать фоновое изображение…",
                WS_TABSTOP | (BS_NOTIFY | BS_OWNERDRAW) as u32,
            ),
            (
                BG_RESET,
                w!("BUTTON"),
                "Вернуть фон темы",
                WS_TABSTOP | (BS_NOTIFY | BS_OWNERDRAW) as u32,
            ),
            (HINT, w!("STATIC"), "", 0),
            (SCROLL, w!("SCROLLBAR"), "", SBS_VERT as u32),
            (
                IDCANCEL,
                w!("BUTTON"),
                "Отменить",
                WS_TABSTOP | (BS_NOTIFY | BS_OWNERDRAW) as u32,
            ),
            (
                IDOK,
                w!("BUTTON"),
                "Сохранить",
                WS_TABSTOP | (BS_NOTIFY | BS_OWNERDRAW) as u32,
            ),
        ] {
            let control = child(hwnd, class, label, style | WS_VISIBLE, id as usize);
            if control.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            SendMessageW(
                control,
                WM_SETFONT,
                if id == TITLE {
                    title_font as usize
                } else {
                    ui.font as usize
                },
                0,
            );
        }
        for (id, names) in [
            (
                HOME_CHOICE,
                &["Экспресс-панель", "Пустая страница", "Свой сайт"][..],
            ),
            (ENGINE, &Search::ALL.map(Search::name)),
            (THEME_CHOICE, &THEMES.map(|(_, _, label)| label)),
        ] {
            for name in names {
                SendMessageW(
                    GetDlgItem(hwnd, id),
                    CB_ADDSTRING,
                    0,
                    wide(name).as_ptr() as isize,
                );
            }
        }
        SendMessageW(GetDlgItem(hwnd, SITE), EM_SETLIMITTEXT, crate::MAX_URL, 0);
        page.reset();
        Ok(page)
    }

    pub unsafe fn reset(&self) {
        let info = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_POS,
            nPos: 0,
            ..Default::default()
        };
        SetScrollInfo(GetDlgItem(self.hwnd, SCROLL), SB_CTL, &info, 0);
        populate(self.hwnd);
        layout_page(self.hwnd);
    }
    pub unsafe fn sync_theme(&self) {
        select_current_theme(self.hwnd);
    }

    pub unsafe fn show(&self, visible: bool) {
        ShowWindow(self.hwnd, if visible { SW_SHOWNA } else { SW_HIDE });
    }
    pub unsafe fn focus(&self) {
        SetFocus(GetDlgItem(self.hwnd, HOME_CHOICE));
    }
    pub unsafe fn resize(&self, y: i32, width: i32, height: i32) {
        if IsWindowVisible(self.hwnd) != 0 {
            place(self.hwnd, 0, y, width, height, 0);
        }
    }
}

unsafe fn select_current_theme(hwnd: HWND) {
    let selection = THEMES
        .iter()
        .position(|(theme, _, _)| *theme == THEME.get())
        .unwrap_or(0);
    SendMessageW(GetDlgItem(hwnd, THEME_CHOICE), CB_SETCURSEL, selection, 0);
}

unsafe fn populate(hwnd: HWND) {
    let cfg = load();
    select_current_theme(hwnd);
    let home = match cfg.home {
        Home::Dial => 0,
        Home::Blank => 1,
        Home::Site => 2,
    };
    SendMessageW(GetDlgItem(hwnd, HOME_CHOICE), CB_SETCURSEL, home, 0);
    let search = Search::ALL.iter().position(|v| *v == cfg.search).unwrap();
    SendMessageW(GetDlgItem(hwnd, ENGINE), CB_SETCURSEL, search, 0);
    let site = GetDlgItem(hwnd, SITE);
    title(site, &cfg.site);
    EnableWindow(site, (home == 2) as i32);
    set_check(GetDlgItem(hwnd, ADS), cfg.block_ads);
    set_check(GetDlgItem(hwnd, SUSPEND), cfg.suspend_tabs);
    title(GetDlgItem(hwnd, HINT), "");
}

struct PageMetrics {
    dpi: i32,
    left: i32,
    width: i32,
    height: i32,
    scroll: SCROLLINFO,
}
impl PageMetrics {
    unsafe fn read(hwnd: HWND) -> Self {
        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect);
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let width = (rect.right - 48 * dpi / 96).clamp(1, 680 * dpi / 96);
        let mut scroll = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_ALL,
            ..Default::default()
        };
        GetScrollInfo(GetDlgItem(hwnd, SCROLL), SB_CTL, &mut scroll);
        Self {
            dpi,
            left: (rect.right - width) / 2,
            width,
            height: rect.bottom,
            scroll,
        }
    }
    fn s(&self, n: i32) -> i32 {
        n * self.dpi / 96
    }
    fn y(&self, n: i32) -> i32 {
        self.s(n) - self.scroll.nPos
    }
    fn rect(&self, y: i32, height: i32) -> RECT {
        RECT {
            left: self.left,
            top: self.y(y),
            right: self.left + self.width,
            bottom: self.y(y + height),
        }
    }
}

unsafe fn layout_page(hwnd: HWND) {
    let mut m = PageMetrics::read(hwnd);
    let bar = GetDlgItem(hwnd, SCROLL);
    m.scroll.fMask = SIF_RANGE | SIF_PAGE;
    m.scroll.nMin = 0;
    m.scroll.nMax = m.s(630);
    m.scroll.nPage = m.height.max(1) as u32;
    SetScrollInfo(bar, SB_CTL, &m.scroll, 0);
    let mut client = RECT::default();
    GetClientRect(hwnd, &mut client);
    let bar_width = m.s(16);
    place(
        bar,
        client.right - bar_width,
        0,
        bar_width,
        m.height,
        if m.height > 0 && m.height <= m.scroll.nMax {
            SWP_SHOWWINDOW
        } else {
            SWP_HIDEWINDOW
        },
    );
    m.scroll.fMask = SIF_POS;
    GetScrollInfo(bar, SB_CTL, &mut m.scroll);
    let s = |n| m.s(n);
    let col = (m.width - s(56)) / 2;
    let inside = m.width - s(40);
    for (id, x, y, w, h) in [
        (TITLE, 0, 22, m.width, 44),
        (107, s(20), 126, col, 22),
        (HOME_CHOICE, s(20), 154, col, 150),
        (108, s(36) + col, 126, col, 22),
        (ENGINE, s(36) + col, 154, col, 150),
        (109, s(20), 194, inside, 22),
        (SITE, s(20), 221, inside, 27),
        (ADS, s(20), 318, inside, 30),
        (SUSPEND, s(20), 350, inside, 30),
        (THEME_LABEL, s(20), 452, inside, 22),
        (THEME_CHOICE, s(20), 480, col, 150),
        (BG_CHOOSE, s(20), 520, inside - s(158), 32),
        (BG_RESET, m.width - s(166), 520, s(146), 32),
        (HINT, 0, 575, (m.width - s(232)).max(1), 40),
        (IDCANCEL, m.width - s(216), 576, s(100), 36),
        (IDOK, m.width - s(108), 576, s(108), 36),
    ] {
        place(GetDlgItem(hwnd, id), m.left + x, m.y(y), w, s(h), 0);
    }
    repaint(hwnd, null());
}

unsafe fn scroll_page(hwnd: HWND, command: usize, wheel: i32) {
    let mut m = PageMetrics::read(hwnd);
    let step = m.s(44);
    let current = m.scroll.nPos;
    m.scroll.nPos = match command as i32 {
        SB_TOP => 0,
        SB_BOTTOM => m.scroll.nMax,
        SB_LINEUP => current - step,
        SB_LINEDOWN => current + step,
        SB_PAGEUP => current - m.scroll.nPage as i32,
        SB_PAGEDOWN => current + m.scroll.nPage as i32,
        SB_THUMBTRACK | SB_THUMBPOSITION => m.scroll.nTrackPos,
        _ => current - wheel * step / 120,
    };
    m.scroll.fMask = SIF_POS;
    SetScrollInfo(GetDlgItem(hwnd, SCROLL), SB_CTL, &m.scroll, 0);
    layout_page(hwnd);
}

unsafe fn paint_page(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    let p = Palette::current();
    let m = PageMetrics::read(hwnd);
    let saved = SaveDC(dc);
    FillRect(dc, &ps.rcPaint, brush(dc, p.paper));
    SelectObject(
        dc,
        SendMessageW(GetDlgItem(hwnd, SITE), WM_GETFONT, 0, 0) as _,
    );
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, p.ink);
    for (y, height, heading) in [
        (83, 185, w!("Запуск и поиск")),
        (283, 112, w!("Конфиденциальность и память")),
        (410, 154, w!("Оформление")),
    ] {
        rounded(dc, m.rect(y, height), m.s(20), p.field, Some(p.line));
        let mut label = m.rect(y + 13, 22);
        label.left += m.s(20);
        DrawTextW(
            dc,
            heading,
            -1,
            &mut label,
            DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
    }
    RestoreDC(dc, saved);
    EndPaint(hwnd, &ps);
}

unsafe fn paint_control(item: &DRAWITEMSTRUCT) {
    let dc = item.hDC;
    let saved = SaveDC(dc);
    let p = Palette::current();
    let r = item.rcItem;
    let id = item.CtlID as i32;
    let check = matches!(id, ADS | SUSPEND);
    let focused = item.itemState & ODS_FOCUS != 0 && item.itemState & ODS_NOFOCUSRECT == 0;
    let pressed = item.itemState & ODS_SELECTED != 0;
    let s = |n| n * GetDpiForWindow(item.hwndItem).max(96) as i32 / 96;
    let mut label = r;
    let inside_card = check || matches!(id, BG_CHOOSE | BG_RESET);
    FillRect(
        dc,
        &r,
        brush(dc, if inside_card { p.field } else { p.paper }),
    );
    if check {
        let on = !GetPropW(item.hwndItem, CUSTOM).is_null();
        let top = (r.bottom - s(18)) / 2;
        let box_rect = RECT {
            left: 0,
            top,
            right: s(18),
            bottom: top + s(18),
        };
        rounded(
            dc,
            box_rect,
            s(5),
            if on { p.hover } else { p.paper },
            Some(if on || focused { p.accent } else { p.line }),
        );
        if on {
            icons::checkmark(dc, box_rect, p.accent);
        }
        label.left += s(29);
    } else {
        rounded(
            dc,
            r,
            s(16),
            if id == IDOK || pressed {
                p.hover
            } else {
                p.field
            },
            Some(if focused { p.accent } else { p.line }),
        );
    }
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, p.ink);
    SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as _);
    DrawTextW(
        dc,
        wide(&value(item.hwndItem)).as_ptr(),
        -1,
        &mut label,
        DT_SINGLELINE
            | DT_VCENTER
            | DT_NOPREFIX
            | DT_END_ELLIPSIS
            | if check { DT_LEFT } else { DT_CENTER },
    );
    RestoreDC(dc, saved);
}

unsafe extern "system" fn page_proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_SIZE => {
            layout_page(hwnd);
            0
        }
        WM_VSCROLL => {
            scroll_page(hwnd, wp & 0xffff, 0);
            0
        }
        WM_MOUSEWHEEL => {
            scroll_page(hwnd, u16::MAX as usize, (wp >> 16) as i16 as i32);
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_page(hwnd);
            0
        }
        WM_DRAWITEM => {
            paint_control(&*(lp as *const DRAWITEMSTRUCT));
            1
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let dc = wp as HDC;
            let p = Palette::current();
            let bg = if matches!(GetDlgCtrlID(lp as HWND), TITLE | HINT) {
                p.paper
            } else {
                p.field
            };
            SetTextColor(dc, p.ink);
            SetBkColor(dc, bg);
            brush(dc, bg) as isize
        }
        WM_COMMAND
            if lp != 0 && matches!((wp >> 16) as u32, EN_SETFOCUS | CBN_SETFOCUS | BN_SETFOCUS) =>
        {
            let r = in_frame(hwnd, lp as HWND);
            let mut m = PageMetrics::read(hwnd);
            let margin = m.s(10);
            if r.top < margin || r.bottom > m.height - margin {
                m.scroll.nPos += if r.top < margin {
                    r.top - margin
                } else {
                    r.bottom - m.height + margin
                };
                m.scroll.fMask = SIF_POS;
                SetScrollInfo(GetDlgItem(hwnd, SCROLL), SB_CTL, &m.scroll, 0);
                layout_page(hwnd);
            }
            0
        }
        WM_COMMAND => {
            let id = (wp & 0xffff) as i32;
            match id {
                IDOK => {
                    let status =
                        read_page(hwnd).map_or_else(|e| e, |_| "Настройки сохранены".into());
                    title(GetDlgItem(hwnd, HINT), &status);
                }
                IDCANCEL => populate(hwnd),
                ADS | SUSPEND if wp >> 16 == BN_CLICKED as usize => {
                    let checkbox = GetDlgItem(hwnd, id);
                    set_check(checkbox, GetPropW(checkbox, CUSTOM).is_null());
                }
                THEME_CHOICE if wp >> 16 == CBN_SELCHANGE as usize => {
                    let index = SendMessageW(GetDlgItem(hwnd, THEME_CHOICE), CB_GETCURSEL, 0, 0);
                    if let Some((_, action, _)) = THEMES.get(index as usize) {
                        PostMessageW(GetParent(hwnd), ACTION, *action, 0);
                    }
                }
                BG_CHOOSE | BG_RESET if wp >> 16 == BN_CLICKED as usize => {
                    let action = if id == BG_CHOOSE {
                        WALLPAPER
                    } else {
                        CLEAR_WALLPAPER
                    };
                    PostMessageW(GetParent(hwnd), ACTION, action, 0);
                }
                HOME_CHOICE if wp >> 16 == CBN_SELCHANGE as usize => {
                    let custom =
                        SendMessageW(GetDlgItem(hwnd, HOME_CHOICE), CB_GETCURSEL, 0, 0) == 2;
                    EnableWindow(GetDlgItem(hwnd, SITE), custom as i32);
                }
                _ => {}
            }
            0
        }
        WM_DESTROY => {
            for id in [ADS, SUSPEND] {
                RemovePropW(GetDlgItem(hwnd, id), CUSTOM);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn add_site_proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_COMMAND => match (wp & 0xffff) as i32 {
            IDOK => {
                match submit_site(hwnd) {
                    Ok(()) => {
                        DestroyWindow(hwnd);
                    }
                    Err(e) => title(GetDlgItem(hwnd, HINT), &e),
                }
                0
            }
            IDCANCEL => {
                DestroyWindow(hwnd);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        },
        WM_CTLCOLORSTATIC => {
            SetBkMode(wp as HDC, TRANSPARENT as i32);
            GetSysColorBrush(COLOR_WINDOW) as isize
        }
        WM_DESTROY => {
            WINDOW.set(null_mut());
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
pub const ADD_SITE: u32 = WM_APP + 41;
const NEW_URL: i32 = 130;
const NEW_NAME: i32 = 131;
thread_local! {static SAVED_SITE: std::cell::RefCell<Option<Shortcut>> = const { std::cell::RefCell::new(None) };}

pub fn take_site() -> Option<Shortcut> {
    SAVED_SITE.take()
}

unsafe fn submit_site(hwnd: HWND) -> Result<(), String> {
    let url = crate::address(&value(GetDlgItem(hwnd, NEW_URL)))?;
    let name = value(GetDlgItem(hwnd, NEW_NAME));
    let name = name.trim();
    let name = if name.is_empty() {
        url.host_str().unwrap_or_default()
    } else {
        name
    };
    SAVED_SITE.replace(Some(Shortcut {
        name: name.into(),
        url: url.into(),
    }));
    PostMessageW(GetWindow(hwnd, GW_OWNER), ADD_SITE, 0, 0);
    Ok(())
}

pub unsafe fn add_site(ui: &Controls) -> Result<(), String> {
    if !WINDOW.get().is_null() {
        SetForegroundWindow(WINDOW.get());
        return Ok(());
    }
    let class = w!("GGAddSite");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(add_site_proc),
        hInstance: GetModuleHandleW(null()),
        lpszClassName: class,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: GetSysColorBrush(COLOR_WINDOW),
        ..Default::default()
    };
    RegisterClassW(&wc);
    let s = |n| ui.scale(n);
    let mut parent = RECT::default();
    GetWindowRect(ui.frame, &mut parent);
    let popup = CreateWindowExW(
        WS_EX_CONTROLPARENT,
        class,
        w!("Добавить сайт"),
        WS_CAPTION | WS_SYSMENU | WS_POPUP,
        (parent.left + parent.right - s(432)) / 2,
        (parent.top + parent.bottom - s(250)) / 2,
        s(432),
        s(250),
        ui.frame,
        null_mut(),
        wc.hInstance,
        null(),
    );
    if popup.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    WINDOW.set(popup);
    let control = |class, label: &str, style, id, left, top, width, height| {
        let hwnd = child(popup, class, label, style | WS_VISIBLE, id);
        MoveWindow(hwnd, s(left), s(top), s(width), s(height), 0);
        SendMessageW(hwnd, WM_SETFONT, ui.font as usize, 0);
        hwnd
    };
    control(w!("STATIC"), "Адрес сайта", 0, 0, 20, 17, 376, 21);
    let url = control(
        w!("EDIT"),
        "",
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
        NEW_URL as usize,
        20,
        41,
        376,
        28,
    );
    SendMessageW(url, EM_SETLIMITTEXT, crate::MAX_URL, 0);
    SendMessageW(url, EM_SETCUEBANNER, 1, w!("https://example.org") as isize);
    control(
        w!("STATIC"),
        "Название (необязательно)",
        0,
        0,
        20,
        82,
        376,
        21,
    );
    let name = control(
        w!("EDIT"),
        "",
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
        NEW_NAME as usize,
        20,
        106,
        376,
        28,
    );
    SendMessageW(name, EM_SETLIMITTEXT, 64, 0);
    control(w!("STATIC"), "", 0, HINT as usize, 20, 139, 376, 23);
    control(
        w!("BUTTON"),
        "Отмена",
        WS_TABSTOP,
        IDCANCEL as usize,
        186,
        172,
        98,
        30,
    );
    control(
        w!("BUTTON"),
        "Добавить",
        WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        IDOK as usize,
        296,
        172,
        100,
        30,
    );
    ShowWindow(popup, SW_SHOW);
    SetFocus(url);
    Ok(())
}
