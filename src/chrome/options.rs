//! Modeless native preferences. The main message pump stays alive during navigation.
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
const FIELDS: i32 = 110;
const HINT: i32 = 122;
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
unsafe fn save(hwnd: HWND) -> Result<(), String> {
    let get = |id| GetDlgItem(hwnd, id);
    let selection = |id| SendMessageW(get(id), CB_GETCURSEL, 0, 0);
    let checked = |id| SendMessageW(get(id), BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
    let mut cfg = Settings {
        home: match selection(HOME_CHOICE) {
            1 => Home::Blank,
            2 => Home::Site,
            _ => Home::Dial,
        },
        site: value(get(SITE)),
        search: Search::ALL[selection(ENGINE).clamp(0, 3) as usize],
        block_ads: checked(ADS),
        suspend_tabs: checked(SUSPEND),
        shortcuts: std::array::from_fn(|i| Shortcut {
            name: value(get(FIELDS + i as i32 * 2)),
            url: value(get(FIELDS + i as i32 * 2 + 1)),
        }),
    };
    cfg.validate()?;
    cfg.save(&file().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let mut next = null_mut();
    loop {
        next = FindWindowExW(null_mut(), next, w!("GGWebWindow"), null());
        if next.is_null() {
            break;
        }
        PostMessageW(next, OPTIONS_CHANGED, 0, 0);
    }
    Ok(())
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_COMMAND => match (wp & 0xffff) as i32 {
            IDOK => {
                let result = if GetDlgItem(hwnd, NEW_URL).is_null() {
                    save(hwnd)
                } else {
                    submit_site(hwnd)
                };
                match result {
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
            HOME_CHOICE if wp >> 16 == CBN_SELCHANGE as usize => {
                let custom = SendMessageW(GetDlgItem(hwnd, HOME_CHOICE), CB_GETCURSEL, 0, 0) == 2;
                EnableWindow(GetDlgItem(hwnd, SITE), custom as i32);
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
pub unsafe fn show(ui: &Controls) -> Result<(), String> {
    if !WINDOW.get().is_null() {
        SetForegroundWindow(WINDOW.get());
        return Ok(());
    }
    let module = GetModuleHandleW(null());
    let class = w!("GGBrowserSettings");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(procedure),
        hInstance: module,
        lpszClassName: class,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: GetSysColorBrush(COLOR_WINDOW),
        ..Default::default()
    };
    RegisterClassW(&wc);
    let scale = |v: i32| v * ui.dpi / 96;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: scale(576),
        bottom: scale(532),
    };
    let style = WS_CAPTION | WS_SYSMENU | WS_POPUP;
    AdjustWindowRectEx(&mut rect, style, 0, WS_EX_CONTROLPARENT);
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    let mut parent = RECT::default();
    GetWindowRect(ui.frame, &mut parent);
    let hwnd = CreateWindowExW(
        WS_EX_CONTROLPARENT,
        class,
        w!("Настройки GG Browser"),
        style,
        (parent.left + parent.right - width) / 2,
        (parent.top + parent.bottom - height) / 2,
        width,
        height,
        ui.frame,
        null_mut(),
        module,
        null(),
    );
    if hwnd.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    WINDOW.set(hwnd);
    let child = |class, text: &str, style: u32, id: i32, x, y, w, h| {
        let ctrl = CreateWindowExW(
            0,
            class,
            wide(text).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            scale(x),
            scale(y),
            scale(w),
            scale(h),
            hwnd,
            id as usize as _,
            module,
            null(),
        );
        SendMessageW(ctrl, WM_SETFONT, ui.font as usize, 0);
        ctrl
    };
    let label = |text, x, y, w| child(w!("STATIC"), text, 0, -1, x, y, w, 21);
    let combo = |id, x, y, w, names: &[&str], selected| {
        let c = child(
            w!("COMBOBOX"),
            "",
            WS_TABSTOP | CBS_DROPDOWNLIST as u32,
            id,
            x,
            y,
            w,
            150,
        );
        for name in names {
            SendMessageW(c, CB_ADDSTRING, 0, wide(name).as_ptr() as isize);
        }
        SendMessageW(c, CB_SETCURSEL, selected, 0);
        c
    };
    let edit = |id, text: &str, x, y, w, limit| {
        let e = child(
            w!("EDIT"),
            text,
            WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
            id,
            x,
            y,
            w,
            25,
        );
        SendMessageW(e, EM_SETLIMITTEXT, limit, 0);
        SendMessageW(e, EM_SETMARGINS, 3, 6 | (6 << 16));
        e
    };
    let cfg = &ui.settings;
    label("При запуске и в новой вкладке", 22, 20, 260);
    let home = combo(
        HOME_CHOICE,
        22,
        44,
        260,
        &["Экспресс-панель", "Пустая страница", "Свой сайт"],
        match cfg.home {
            Home::Dial => 0,
            Home::Blank => 1,
            Home::Site => 2,
        },
    );
    label("Поисковик в адресной строке", 299, 20, 255);
    combo(
        ENGINE,
        299,
        44,
        255,
        &Search::ALL.map(Search::name),
        Search::ALL.iter().position(|v| *v == cfg.search).unwrap(),
    );
    label("Адрес начальной страницы", 22, 83, 400);
    let site = edit(SITE, &cfg.site, 22, 108, 532, crate::MAX_URL);
    EnableWindow(site, (cfg.home == Home::Site) as i32);
    label("Экспресс-панель", 22, 154, 240);
    label("Название", 22, 181, 160);
    label("Адрес сайта", 204, 181, 350);
    for (i, s) in cfg.shortcuts.iter().enumerate() {
        let y = 205 + 32 * i as i32;
        edit(FIELDS + i as i32 * 2, &s.name, 22, y, 171, 40);
        edit(
            FIELDS + i as i32 * 2 + 1,
            &s.url,
            204,
            y,
            350,
            crate::MAX_URL,
        );
    }
    let adblock = child(
        w!("BUTTON"),
        "Блокировать запросы к рекламным сетям",
        WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        ADS,
        22,
        376,
        530,
        29,
    );
    SendMessageW(adblock, BM_SETCHECK, cfg.block_ads as usize, 0);
    let suspend = child(
        w!("BUTTON"),
        "Приостанавливать неактивные вкладки без звука",
        WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        SUSPEND,
        22,
        407,
        530,
        29,
    );
    SendMessageW(suspend, BM_SETCHECK, cfg.suspend_tabs as usize, 0);
    child(w!("STATIC"), "", 0, HINT, 22, 442, 532, 26);
    child(
        w!("BUTTON"),
        "Отмена",
        WS_TABSTOP,
        IDCANCEL,
        319,
        480,
        107,
        33,
    );
    child(
        w!("BUTTON"),
        "Сохранить",
        WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        IDOK,
        437,
        480,
        117,
        33,
    );
    ShowWindow(hwnd, SW_SHOW);
    SetFocus(home);
    Ok(())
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
        lpfnWndProc: Some(procedure),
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
