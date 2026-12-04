//! The native home needs no runtime. COM events are delivered back to the owning UI loop.
#![allow(unsafe_op_in_unsafe_fn)]
mod events;
mod library;
use events::*;
use gg_browser::{address, chrome::*};
use std::{
    cell::RefCell,
    collections::VecDeque,
    ptr::{null, null_mut},
    rc::Rc,
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{
        Foundation::{E_POINTER, HWND as WinHwnd, RECT as WinRect},
        System::Com::*,
    },
    core::{Interface, PCWSTR, Result as WinResult},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{Controls::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const UPDATE: u32 = WM_APP + 30;
const FOCUS_ADDRESS: usize = 50;
const NEXT_TAB: usize = 51;
const PREV_TAB: usize = 52;

#[derive(Clone)]
struct Queue {
    frame: HWND,
    events: Rc<RefCell<VecDeque<Event>>>,
}
impl Queue {
    fn send(&self, event: Event) {
        self.events.borrow_mut().push_back(event);
        unsafe {
            PostMessageW(self.frame, UPDATE, 0, 0);
        }
    }
}
enum Event {
    Environment(WinResult<ICoreWebView2Environment>),
    Controller(u64, WinResult<ICoreWebView2Controller>),
    Changed(u64),
    Loading(u64, bool),
    Error(u64, String),
    NewTab(String),
    Popup(Popup),
    Close(u64),
}
struct Popup {
    args: ICoreWebView2NewWindowRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
}
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = self.deferral.Complete();
        }
    }
}
enum Destination {
    Url(String),
    Popup(Popup),
}
struct View {
    controller: ICoreWebView2Controller,
    core: ICoreWebView2,
}
impl View {
    unsafe fn visible(&self, visible: bool) -> WinResult<()> {
        self.controller.SetIsVisible(visible)?;
        if let Ok(view) = self.core.cast::<ICoreWebView2_19>() {
            let level = if visible {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
            } else {
                COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
            };
            // Older runtimes still support visibility and normal background throttling.
            let _ = view.SetMemoryUsageTargetLevel(level);
        }
        Ok(())
    }
}
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            let _ = self.controller.Close();
        }
    }
}
struct Tab {
    id: u64,
    url: String,
    title: String,
    status: String,
    draft: Option<String>,
    pending: Option<Destination>,
    dormant: bool,
    creating: bool,
    view: Option<View>,
}
struct Browser {
    ui: Controls,
    queue: Queue,
    tabs: Vec<Tab>,
    active: usize,
    next: u64,
    closed: VecDeque<String>,
    env: Option<ICoreWebView2Environment>,
    starting: bool,
    com: bool,
    points: i32,
}
impl Browser {
    fn save_session(&self) -> std::io::Result<()> {
        let tabs: Vec<_> = self.tabs.iter().map(|t| (&t.url, &t.title)).collect();
        let path = library::profile()?.join("web-session.json");
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&tmp, serde_json::to_vec(&(self.active, tabs))?)?;
        std::fs::rename(tmp, path)
    }
    unsafe fn restore(&mut self) -> bool {
        let Some(data) = library::profile()
            .ok()
            .and_then(|p| std::fs::read(p.join("web-session.json")).ok())
        else {
            return false;
        };
        let Ok((active, tabs)) = serde_json::from_slice::<(usize, Vec<(String, String)>)>(&data)
        else {
            return false;
        };
        if tabs.is_empty() {
            return false;
        }
        for (url, title) in tabs {
            let i = self.tab(true);
            if let Ok(url) = url::Url::parse(&url)
                .map_err(|_| ())
                .and_then(|u| gg_browser::web_url(u).map_err(|_| ()))
            {
                self.tabs[i].url = url.into();
                self.tabs[i].title = title;
                self.tabs[i].dormant = true;
                self.label(i, false);
            }
        }
        self.active = active.min(self.tabs.len() - 1);
        self.select(self.active);
        true
    }
    unsafe fn tab(&mut self, background: bool) -> usize {
        let index = self.tabs.len();
        self.next += 1;
        self.tabs.push(Tab {
            id: self.next,
            url: String::new(),
            title: "Новая вкладка".into(),
            status: String::new(),
            draft: None,
            pending: None,
            dormant: false,
            creating: false,
            view: None,
        });
        self.label(index, true);
        if !background {
            self.select(index);
            self.ui.address_focus();
        } else {
            self.layout();
        }
        index
    }
    unsafe fn label(&self, i: usize, insert: bool) {
        self.ui.tab_label(i, &self.tabs[i].title, insert);
    }
    unsafe fn select(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if self.active != i
            && let Some(old) = self.tabs.get_mut(self.active)
        {
            let draft = value(self.ui.edit);
            old.draft = (draft != old.url).then_some(draft);
            if let Some(v) = &old.view {
                let _ = v.visible(false);
            }
        }
        self.active = i;
        self.wake();
        self.display();
        if let Some(v) = &self.tabs[i].view {
            let _ = v
                .controller
                .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    }
    unsafe fn wake(&mut self) {
        let t = &mut self.tabs[self.active];
        if std::mem::take(&mut t.dormant) {
            let url = t.url.clone();
            self.navigate(self.active, url);
        }
    }
    fn refresh_tiles(&mut self) -> std::io::Result<()> {
        self.ui.extra_tiles = library::read("Dial")?;
        self.ui.dial_page = self.ui.dial_page.min(self.ui.extra_tiles.len().div_ceil(4));
        Ok(())
    }
    unsafe fn display(&self) {
        let t = &self.tabs[self.active];
        let home = t.view.is_none() && t.pending.is_none();
        SendMessageW(self.ui.tabs, TCM_SETCURSEL, self.active, 0);
        title(self.ui.edit, t.draft.as_deref().unwrap_or(&t.url));
        title(self.ui.frame, &format!("{} — GG Browser", t.title));
        self.feedback(&t.status);
        self.ui.start_page(home);
        self.layout();
        if let Some(v) = &t.view {
            let _ = v.visible(true);
        }
        self.navigation();
    }
    unsafe fn feedback(&self, text: &str) {
        title(self.ui.status, text);
        ShowWindow(
            self.ui.status,
            if text.is_empty() { SW_HIDE } else { SW_SHOW },
        );
    }
    unsafe fn layout(&self) {
        self.ui.layout();
        if let Some(v) = self.tabs.get(self.active).and_then(|t| t.view.as_ref()) {
            let mut rect = RECT::default();
            GetWindowRect(self.ui.page, &mut rect);
            MapWindowPoints(
                null_mut(),
                self.ui.frame,
                (&mut rect as *mut RECT).cast(),
                2,
            );
            let _ = v.controller.SetBounds(WinRect {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            });
            let _ = v.controller.NotifyParentWindowPositionChanged();
        }
    }
    unsafe fn navigation(&self) {
        let mut back = windows::core::BOOL(0);
        let mut forward = back;
        if let Some(v) = &self.tabs[self.active].view {
            let _ = v.core.CanGoBack(&mut back);
            let _ = v.core.CanGoForward(&mut forward);
        }
        EnableWindow(self.ui.buttons[BACK - 1], back.0);
        EnableWindow(self.ui.buttons[FORWARD - 1], forward.0);
    }
    unsafe fn close(&mut self, i: usize) {
        let active_id = self.tabs[self.active].id;
        let closed = self.tabs.remove(i);
        if !closed.url.is_empty() {
            if self.closed.len() == 32 {
                self.closed.pop_front();
            }
            self.closed.push_back(closed.url);
        }
        if self
            .tabs
            .iter()
            .all(|t| t.view.is_none() && t.pending.is_none() && !t.creating)
        {
            self.env = None;
        }
        SendMessageW(self.ui.tabs, TCM_DELETEITEM, i, 0);
        if self.tabs.is_empty() {
            self.active = 0;
            let i = self.tab(false);
            if let Some(url) = self.ui.settings.start_url().map(str::to_owned) {
                self.navigate(i, url);
            }
            return;
        }
        self.active = self
            .tabs
            .iter()
            .position(|t| t.id == active_id)
            .unwrap_or(i.min(self.tabs.len() - 1));
        self.wake();
        self.display();
    }
    unsafe fn navigate(&mut self, i: usize, input: String) {
        let url = match address(&input) {
            Ok(u) => u.to_string(),
            Err(e) => {
                self.feedback(&e);
                return;
            }
        };
        let t = &mut self.tabs[i];
        t.draft = None;
        t.url = url.clone();
        t.status = "Загрузка…".into();
        if let Some(v) = &t.view {
            if let Err(e) = v.core.Navigate(PCWSTR(wide(&url).as_ptr())) {
                self.fail(i, e.to_string());
            }
            return;
        }
        t.pending = Some(Destination::Url(url));
        self.start(i);
        if i == self.active {
            self.display();
        }
    }
    unsafe fn start(&mut self, i: usize) {
        if let Some(environment) = &self.env {
            let tab = &mut self.tabs[i];
            if tab.creating {
                return;
            }
            let queue = self.queue.clone();
            let id = tab.id;
            let callback = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                move |result, ctrl| {
                    queue.send(Event::Controller(
                        id,
                        result.and_then(|_| ctrl.ok_or_else(|| E_POINTER.into())),
                    ));
                    Ok(())
                },
            ));
            let result =
                environment.CreateCoreWebView2Controller(WinHwnd(self.ui.frame), &callback);
            match result {
                Ok(()) => tab.creating = true,
                Err(e) => self.fail(i, e.to_string()),
            }
        } else if !self.starting {
            self.starting = true;
            let result = (|| -> std::result::Result<(), String> {
                if !self.com {
                    CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                        .ok()
                        .map_err(|e| e.to_string())?;
                    self.com = true;
                }
                let dir = std::path::PathBuf::from(
                    std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA")?,
                )
                .join("GG Browser")
                .join("WebView2");
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                use std::os::windows::ffi::OsStrExt;
                let path: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
                let queue = self.queue.clone();
                let callback = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
                    move |result, env| {
                        queue.send(Event::Environment(
                            result.and_then(|_| env.ok_or_else(|| E_POINTER.into())),
                        ));
                        Ok(())
                    },
                ));
                CreateCoreWebView2EnvironmentWithOptions(
                    PCWSTR::null(),
                    PCWSTR(path.as_ptr()),
                    None,
                    &callback,
                )
                .map_err(|e| e.to_string())
            })();
            if let Err(e) = result {
                self.environment_failed(&e);
            }
        }
    }
    unsafe fn environment_failed(&mut self, e: &str) {
        self.starting = false;
        for i in 0..self.tabs.len() {
            if self.tabs[i].pending.is_some() {
                self.fail(i,format!("WebView2 недоступен. Установите Microsoft Edge WebView2 Runtime или выберите «Чтение». {e}"));
            }
        }
    }
    unsafe fn fail(&mut self, i: usize, error: String) {
        let t = &mut self.tabs[i];
        t.pending = None;
        t.creating = false;
        t.status = error;
        if i == self.active {
            self.display();
        }
    }
    unsafe fn event(&mut self, event: Event) {
        match event {
            Event::Environment(Ok(env)) => {
                self.starting = false;
                if !self.tabs.iter().any(|t| t.pending.is_some()) {
                    return;
                }
                self.env = Some(env);
                for i in 0..self.tabs.len() {
                    if self.tabs[i].pending.is_some() {
                        self.start(i);
                    }
                }
            }
            Event::Environment(Err(e)) => self.environment_failed(&e.to_string()),
            Event::Controller(id, res) => {
                let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
                    if let Ok(ctrl) = res {
                        let _ = ctrl.Close();
                    }
                    return;
                };
                self.tabs[i].creating = false;
                let res = res.and_then(|ctrl| {
                    let core = ctrl.CoreWebView2()?;
                    let view = View {
                        controller: ctrl,
                        core,
                    };
                    view.visible(false)?;
                    view.controller.SetZoomFactor(self.points as f64 / 13.)?;
                    install(&view, self.env.as_ref().unwrap(), id, &self.queue)?;
                    match self.tabs[i].pending.take() {
                        Some(Destination::Url(url)) => {
                            view.core.Navigate(PCWSTR(wide(&url).as_ptr()))?
                        }
                        Some(Destination::Popup(popup)) => popup.args.SetNewWindow(&view.core)?,
                        None => return Ok(()),
                    }
                    self.tabs[i].view = Some(view);
                    Ok(())
                });
                if let Err(e) = res {
                    self.fail(i, e.to_string());
                }
                if i == self.active {
                    self.display();
                }
            }
            Event::Changed(id) => {
                let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
                    return;
                };
                let t = &mut self.tabs[i];
                let Some(v) = &t.view else {
                    return;
                };
                let url = read(|p| v.core.Source(p)).unwrap_or_default();
                let name = read(|p| v.core.DocumentTitle(p)).unwrap_or_default();
                t.title = if name.trim().is_empty() {
                    url.clone()
                } else {
                    name
                };
                let changed = t.url != url;
                let show_source = i == self.active
                    && (GetFocus() != self.ui.edit || value(self.ui.edit) == t.url);
                t.url = url;
                self.label(i, false);
                if i == self.active {
                    title(
                        self.ui.frame,
                        &format!("{} — GG Browser", self.tabs[i].title),
                    );
                    if changed && show_source {
                        title(self.ui.edit, &self.tabs[i].url);
                        self.tabs[i].draft = None;
                    }
                    self.navigation();
                }
            }
            Event::Loading(id, loading) => {
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                    t.status = if loading { "Загрузка…" } else { "" }.into();
                    if id == self.tabs[self.active].id {
                        self.feedback(&self.tabs[self.active].status);
                        self.layout();
                    }
                }
            }
            Event::Error(id, msg) => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                    self.fail(i, msg);
                }
            }
            Event::NewTab(url) => {
                let i = self.tab(true);
                self.navigate(i, url);
            }
            Event::Popup(popup) => {
                let i = self.tab(false);
                self.tabs[i].pending = Some(Destination::Popup(popup));
                self.start(i);
            }
            Event::Close(id) => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                    self.close(i);
                }
            }
        }
    }
    unsafe fn saved_links(&mut self, action: usize) -> std::io::Result<()> {
        let folder = if matches!(action, SAVE_TILE | REMOVE_TILE) {
            "Dial"
        } else {
            "Bookmarks"
        };
        if matches!(action, SAVE_TILE | SAVE_BOOKMARK) {
            let t = &self.tabs[self.active];
            let Some(url) = url::Url::parse(&t.url)
                .ok()
                .and_then(|u| gg_browser::web_url(u).ok())
            else {
                self.feedback("Сначала откройте сайт");
                return Ok(());
            };
            library::save(
                folder,
                &gg_browser::settings::Shortcut {
                    name: t.title.clone(),
                    url: url.into(),
                },
            )?;
            if action == SAVE_TILE {
                self.refresh_tiles()?;
            }
            self.feedback(if action == SAVE_TILE {
                "Сайт добавлен на экспресс-панель"
            } else {
                "Закладка сохранена"
            });
            return Ok(());
        }
        let links = library::read(folder)?;
        if links.is_empty() {
            self.feedback(if folder=="Dial" {"Чтобы добавить сайт, откройте его и выберите в меню «Добавить сайт на экспресс-панель»"} else {"Закладок пока нет. Откройте сайт и нажмите Ctrl+D"});
        } else if let Some(i) = library::choose(self.ui.frame, &links) {
            let url = &links[i].url;
            if matches!(action, REMOVE_BOOKMARK | REMOVE_TILE) {
                library::remove(folder, url)?;
                if action == REMOVE_TILE {
                    self.refresh_tiles()?;
                    self.display();
                }
            } else {
                self.navigate(self.active, url.clone());
            }
        }
        Ok(())
    }
    unsafe fn action(&mut self, action: usize) -> WinResult<()> {
        let i = self.active;
        match action {
            GO => match self.ui.settings.search.resolve(&value(self.ui.edit)) {
                Ok(url) => self.navigate(i, url.into()),
                Err(e) => self.feedback(&e),
            },
            RESTORE_SESSION => {
                if let Err(e) = library::toggle_restore() {
                    self.feedback(&e.to_string());
                }
            }
            MORE_TILES => {
                self.ui.dial_page =
                    (self.ui.dial_page + 1) % (self.ui.extra_tiles.len().div_ceil(4) + 1);
                self.display();
            }
            REOPEN => {
                if let Some(url) = self.closed.pop_back() {
                    let tab = self.tab(false);
                    self.navigate(tab, url);
                }
            }
            SAVE_TILE | SAVE_BOOKMARK | BOOKMARKS | REMOVE_BOOKMARK | REMOVE_TILE => {
                if let Err(e) = self.saved_links(action) {
                    self.feedback(&e.to_string());
                }
            }
            options::OPTIONS => {
                if let Err(e) = options::show(&self.ui) {
                    message(&e);
                }
            }
            id if (options::DIAL_BASE..options::DIAL_BASE + 4).contains(&id) => {
                if let Some(tile) = self.ui.tiles().get(id - options::DIAL_BASE) {
                    self.navigate(i, tile.url.clone());
                }
            }
            RELOAD if self.tabs[i].view.is_none() && !self.tabs[i].url.is_empty() => {
                self.navigate(i, self.tabs[i].url.clone())
            }
            NEW_TAB => {
                if let Err(e) = self.refresh_tiles() {
                    self.feedback(&e.to_string());
                }
                let i = self.tab(false);
                if let Some(url) = self.ui.settings.start_url().map(str::to_owned) {
                    self.navigate(i, url);
                }
            }
            CLOSE_TAB => self.close(i),
            BRAND => {
                let i = self.tab(false);
                if let Some(url) = self.ui.settings.start_url().map(str::to_owned) {
                    self.navigate(i, url);
                }
            }
            NEXT_TAB | PREV_TAB => {
                let n = self.tabs.len();
                self.select((i + if action == NEXT_TAB { 1 } else { n - 1 }) % n);
            }
            FOCUS_ADDRESS => self.ui.address_focus(),
            MODE_MENU => self.ui.mode_menu(),
            WEB_MODE | READER_MODE => {
                let url = &self.tabs[i].url;
                if let Err(e) = choose_mode(
                    Mode::Web,
                    action,
                    Some(url.as_str()).filter(|s| address(s).is_ok()),
                ) {
                    self.feedback(&e.to_string());
                }
            }
            MENU => self.ui.menu(self.points),
            RESET | LARGER | SMALLER | DARK | PIRATE | LIGHT => {
                match action {
                    DARK => THEME.set(Theme::Dark),
                    LIGHT => THEME.set(Theme::Light),
                    PIRATE => THEME.set(Theme::Pirate),
                    RESET => self.points = 13,
                    LARGER => self.points = (self.points + 1).min(24),
                    _ => self.points = (self.points - 1).max(9),
                }
                if let Err(e) = save_preferences(self.points) {
                    self.feedback(&e.to_string());
                }
                for v in self.tabs.iter().filter_map(|t| t.view.as_ref()) {
                    v.controller.SetZoomFactor(self.points as f64 / 13.)?;
                }
                InvalidateRect(self.ui.frame, null(), 1);
                self.display();
            }
            _ => {
                if let Some(v) = &self.tabs[i].view {
                    match action {
                        BACK => v.core.GoBack()?,
                        FORWARD => v.core.GoForward()?,
                        RELOAD => v.core.Reload()?,
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }
}

pub unsafe fn run(input: Option<String>) -> std::result::Result<(), String> {
    let (theme, points) = preferences();
    THEME.set(theme);
    let ui = Controls::new(Mode::Web)?;
    ShowWindow(ui.page, SW_HIDE);
    let queue = Queue {
        frame: ui.frame,
        events: Default::default(),
    };
    let mut b = Browser {
        ui,
        queue,
        tabs: vec![],
        active: 0,
        next: 0,
        closed: VecDeque::new(),
        env: None,
        starting: false,
        com: false,
        points,
    };
    b.refresh_tiles().map_err(|e| e.to_string())?;
    let restored = input.is_none() && library::restore_enabled() && b.restore();
    if !restored {
        b.tab(false);
    }
    ShowWindow(b.ui.frame, SW_SHOW);
    b.ui.address_focus();
    if !restored && let Some(url) = input.or_else(|| b.ui.settings.start_url().map(str::to_owned)) {
        b.navigate(0, url);
    }
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        if options::dialog_message(&msg) {
            continue;
        }
        match msg.message {
            options::OPTIONS_CHANGED => {
                b.ui.reload_settings();
                if b.tabs[b.active].view.is_none() {
                    b.tabs[b.active].draft = Some(value(b.ui.edit));
                    b.display();
                }
            }
            UPDATE => loop {
                let event = b.queue.events.borrow_mut().pop_front();
                if let Some(e) = event {
                    b.event(e);
                } else {
                    break;
                }
            },
            ACTION => {
                if let Err(e) = b.action(msg.wParam) {
                    b.feedback(&e.to_string());
                }
            }
            SWITCH => b.select(msg.wParam),
            LAYOUT => b.layout(),
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let action = shortcut(msg.wParam as u16).or_else(|| {
                    (msg.wParam == VK_RETURN as usize)
                        .then(|| GetFocus())
                        .and_then(|h| if h == b.ui.edit { Some(GO) } else { None })
                });
                if let Some(action) = action {
                    if let Err(e) = b.action(action) {
                        b.feedback(&e.to_string());
                    }
                    continue;
                }
                if IsDialogMessageW(b.ui.frame, &msg) == 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            _ => {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    if library::restore_enabled()
        && let Err(e) = b.save_session()
    {
        message(&e.to_string());
    }
    b.tabs.clear();
    b.env = None;
    b.queue.events.borrow_mut().clear();
    DeleteObject(b.ui.font);
    let com = b.com;
    drop(b);
    if com {
        CoUninitialize();
    }
    Ok(())
}
