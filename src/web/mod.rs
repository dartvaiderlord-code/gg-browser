//! The native home needs no runtime. COM events are delivered back to the owning UI loop.
#![allow(unsafe_op_in_unsafe_fn)]
mod events;
mod library;
mod memory;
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
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const UPDATE: u32 = WM_APP + 30;
const FOCUS_ADDRESS: usize = 50;
const NEXT_TAB: usize = 51;
const PREV_TAB: usize = 52;

/// Decode displayable UTF-8 escapes while keeping encoded delimiters and controls intact.
fn display_url(raw: &str) -> std::borrow::Cow<'_, str> {
    if !raw.contains('%') {
        return raw.into();
    }
    fn escape(text: &str) -> Option<u8> {
        let hex = text.strip_prefix('%')?.get(..2)?;
        u8::from_str_radix(hex, 16).ok()
    }
    let mut text = raw;
    let mut display = String::with_capacity(raw.len());
    while let Some(i) = text.find('%') {
        display.push_str(&text[..i]);
        text = &text[i..];
        let size = match escape(text) {
            Some(0xc2..=0xdf) => 2,
            Some(0xe0..=0xef) => 3,
            Some(0xf0..=0xf4) => 4,
            _ => 0,
        };
        let mut utf8 = [0; 4];
        let valid = size != 0
            && utf8[..size].iter_mut().enumerate().all(|(i, out)| {
                if let Some(byte) = text.get(i * 3..).and_then(escape) {
                    *out = byte;
                    true
                } else {
                    false
                }
            });
        if valid
            && let Ok(decoded) = std::str::from_utf8(&utf8[..size])
            && decoded.chars().all(|c| c.is_alphanumeric())
        {
            display.push_str(decoded);
            text = &text[size * 3..];
        } else {
            display.push('%');
            text = &text[1..];
        }
    }
    display.push_str(text);
    if url::Url::parse(&display).is_ok_and(|parsed| parsed.as_str() == raw) {
        display.into()
    } else {
        raw.into()
    }
}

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
    AudioChanged(u64),
    Suspended(u64),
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
    suspend_at: Option<std::time::Instant>,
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
        let mut active = self.active;
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                if t.url == options::URL {
                    if i < self.active {
                        active -= 1;
                    }
                    None
                } else {
                    Some((&t.url, &t.title))
                }
            })
            .collect();
        let path = library::profile()?.join("web-session.json");
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(
            &tmp,
            serde_json::to_vec(&(active.min(tabs.len().saturating_sub(1)), tabs))?,
        )?;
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
            suspend_at: None,
            view: None,
        });
        self.label(index, true);
        if !background {
            self.select(index);
            self.ui.address_focus();
        } else {
            self.ui.layout_tabs();
        }
        index
    }
    fn label(&self, i: usize, insert: bool) {
        self.ui.tab_label(i, &self.tabs[i].title, insert);
    }
    unsafe fn select(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        let previous = self.active;
        if previous != i
            && let Some(old) = self.tabs.get_mut(previous)
        {
            let draft = value(self.ui.edit);
            old.draft = (draft != display_url(&old.url)).then_some(draft);
            if let Some(v) = &old.view {
                let _ = v.visible(false);
            }
            title(self.ui.search, "");
        }
        self.active = i;
        self.tabs[i].suspend_at = None;
        self.background_idle(previous);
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
        Ok(())
    }
    unsafe fn display(&self) {
        let t = &self.tabs[self.active];
        let settings = t.url == options::URL;
        let home = !settings && t.view.is_none() && t.pending.is_none();
        self.ui.tab_selected(self.active);
        let address = display_url(&t.url);
        title(self.ui.edit, t.draft.as_deref().unwrap_or(&address));
        title(self.ui.frame, &format!("{} — GG Browser", t.title));
        self.feedback(&t.status);
        self.ui.start_page(home, settings);
        self.layout();
        if let Some(v) = &t.view {
            v.resume();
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
        if i >= self.tabs.len() {
            return;
        }
        let was_active = self.active == i;
        let focus_was_closed = self.ui.focused_tab() == Some(i);
        let active_id = self.tabs[self.active].id;
        let closed = self.tabs.remove(i);
        if !closed.url.is_empty() && closed.url != options::URL {
            if self.closed.len() == 32 {
                self.closed.pop_front();
            }
            self.closed.push_back(closed.url);
        }
        self.release_environment();
        self.arm_memory_timer();
        self.ui.tab_removed(i);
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
        if was_active {
            title(self.ui.search, "");
            self.wake();
            self.display();
            if self.tabs[self.active].view.is_none() {
                self.ui.address_focus();
            }
        } else {
            self.ui.tab_selected(self.active);
            self.layout();
            if focus_was_closed {
                if let Some(view) = &self.tabs[self.active].view {
                    let _ = view
                        .controller
                        .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                } else {
                    SetFocus(self.ui.edit);
                }
            }
        }
    }
    unsafe fn reorder(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let active = self.tabs[self.active].id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self.tabs.iter().position(|tab| tab.id == active).unwrap();
        self.ui.tab_moved(from, to);
        self.ui.tab_selected(self.active);
        self.layout();
    }
    unsafe fn deferred_tab(&mut self, url: Option<String>) {
        let i = self.tab(true);
        if let Some(url) = url.and_then(|text| address(&text).ok()) {
            let tab = &mut self.tabs[i];
            tab.title = url.host_str().unwrap_or("Новая вкладка").into();
            tab.url = url.into();
            tab.dormant = true;
            self.label(i, false);
            self.ui.layout_tabs();
        }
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
        t.dormant = false;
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
                self.fail(
                    i,
                    format!("WebView2 недоступен. Установите Microsoft Edge WebView2 Runtime. {e}"),
                );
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
                    && (GetFocus() != self.ui.edit || value(self.ui.edit) == display_url(&t.url));
                t.url = url;
                self.label(i, false);
                self.ui.layout_tabs();
                if i == self.active {
                    title(
                        self.ui.frame,
                        &format!("{} — GG Browser", self.tabs[i].title),
                    );
                    if changed && show_source {
                        title(self.ui.edit, &display_url(&self.tabs[i].url));
                        self.tabs[i].draft = None;
                    }
                    self.navigation();
                }
            }
            Event::Loading(id, loading) => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                    self.tabs[i].status = if loading { "Загрузка…" } else { "" }.into();
                    if i == self.active {
                        self.feedback(&self.tabs[self.active].status);
                        self.layout();
                    }
                    self.background_idle(i);
                }
            }
            Event::Error(id, msg) => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                    self.fail(i, msg);
                }
            }
            Event::AudioChanged(id) => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                    self.background_idle(i);
                }
            }
            Event::Suspended(id) => self.suspended(id),
            Event::NewTab(url) => self.deferred_tab(Some(url)),
            Event::Popup(popup) => {
                let i = self.tab(true);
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
    unsafe fn open_settings(&mut self) -> std::result::Result<(), String> {
        if let Some(i) = self.tabs.iter().position(|tab| tab.url == options::URL) {
            self.select(i);
            return Ok(());
        }
        if let Some(page) = &self.ui.settings_page {
            page.reset();
        } else {
            self.ui.settings_page = Some(options::Page::new(&self.ui)?);
        }
        let i = self.tab(true);
        self.tabs[i].url = options::URL.into();
        self.tabs[i].title = "Настройки".into();
        self.label(i, false);
        self.select(i);
        if let Some(page) = &self.ui.settings_page {
            page.focus();
        }
        Ok(())
    }

    unsafe fn dial_action(&mut self, slot: usize, context: Option<isize>) {
        let active = &self.tabs[self.active];
        if active.url == options::URL
            || active.view.is_some()
            || active.pending.is_some()
            || self.ui.settings.home != gg_browser::settings::Home::Dial
        {
            return;
        }
        let Some((site, location)) = self.ui.tile(slot) else {
            return;
        };
        let site = site.clone();
        let action = context.map_or(1, |point| dial_menu(self.ui.frame, slot, point));
        match action {
            1 => self.deferred_tab(Some(site.url)),
            2 => {
                let result = match location {
                    TileLocation::Builtin(index) => options::remove_builtin(index, &site),
                    TileLocation::Saved => {
                        library::remove("Dial", &site.url).map(|()| options::notify_windows())
                    }
                };
                match result {
                    Ok(()) => {
                        self.ui.reload_settings();
                        if let Err(e) = self.refresh_tiles() {
                            self.feedback(&e.to_string());
                        }
                        self.layout();
                    }
                    Err(e) => {
                        self.feedback(&e.to_string());
                        self.layout();
                    }
                }
            }
            _ => {}
        }
    }

    fn current_site(&self) -> Option<url::Url> {
        url::Url::parse(&self.tabs[self.active].url)
            .ok()
            .and_then(|url| gg_browser::web_url(url).ok())
    }

    unsafe fn saved_links(&mut self, action: usize) -> std::io::Result<()> {
        let folder = if action == SAVE_TILE {
            "Dial"
        } else {
            "Bookmarks"
        };
        if matches!(action, SAVE_TILE | SAVE_BOOKMARK) {
            let t = &self.tabs[self.active];
            let Some(url) = self.current_site() else {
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
            self.feedback("Закладок пока нет. Откройте сайт и нажмите Ctrl+D");
        } else if let Some(i) = library::choose(self.ui.frame, &links) {
            let url = &links[i].url;
            if action == REMOVE_BOOKMARK {
                library::remove(folder, url)?;
            } else {
                self.navigate(self.active, url.clone());
            }
        }
        Ok(())
    }
    unsafe fn action(&mut self, action: usize) -> WinResult<()> {
        let i = self.active;
        match action {
            GO | HOME_SEARCH => {
                let input = value(if action == GO {
                    self.ui.edit
                } else {
                    self.ui.search
                });
                if input.trim().trim_end_matches('/') == options::URL {
                    if let Err(error) = self.open_settings() {
                        self.feedback(&error);
                    }
                } else {
                    match self.ui.settings.search.resolve(&input) {
                        Ok(url) => self.navigate(i, url.into()),
                        Err(e) => self.feedback(&e),
                    }
                }
            }
            RESTORE_SESSION => {
                if let Err(e) = library::toggle_restore() {
                    self.feedback(&e.to_string());
                }
            }
            WALLPAPER | CLEAR_WALLPAPER => {
                if let Err(e) = wallpaper::change(self.ui.frame, action == CLEAR_WALLPAPER) {
                    message(&e);
                }
                self.display();
            }
            REOPEN => {
                if let Some(url) = self.closed.pop_back() {
                    let tab = self.tab(false);
                    self.navigate(tab, url);
                }
            }
            SAVE_TILE | SAVE_BOOKMARK | BOOKMARKS | REMOVE_BOOKMARK => {
                if let Err(e) = self.saved_links(action) {
                    self.feedback(&e.to_string());
                }
            }
            options::OPTIONS => {
                if let Err(e) = self.open_settings() {
                    message(&e);
                }
            }
            id if id >= options::DIAL_BASE => {
                if let Some((tile, _)) = self.ui.tile(id - options::DIAL_BASE) {
                    self.navigate(i, tile.url.clone());
                } else if let Err(error) = options::add_site(&self.ui) {
                    message(&error);
                }
            }
            RELOAD if self.tabs[i].url == options::URL => {
                if let Some(page) = &self.ui.settings_page {
                    page.reset();
                }
            }
            RELOAD if self.tabs[i].view.is_none() && !self.tabs[i].url.is_empty() => {
                self.navigate(i, self.tabs[i].url.clone())
            }
            NEW_TAB => {
                if let Err(e) = self.refresh_tiles() {
                    self.feedback(&e.to_string());
                }
                self.deferred_tab(self.ui.settings.start_url().map(str::to_owned));
            }
            DISCARD_BACKGROUND => self.discard_background(),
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
            OVERFLOW => self.ui.tab_menu(),
            CUSTOMIZE => self.ui.customize(),
            STAR => self.ui.bookmarks(self.current_site().is_some()),
            MENU => self.ui.menu(self.points, self.current_site().is_some()),
            DARK | PIRATE | LIGHT => {
                let theme = match action {
                    DARK => Theme::Dark,
                    LIGHT => Theme::Light,
                    _ => Theme::Pirate,
                };
                let previous = THEME.replace(theme);
                if let Err(e) = save_preferences(self.points) {
                    THEME.set(previous);
                    self.feedback(&e.to_string());
                }
                if let Some(page) = &self.ui.settings_page {
                    page.sync_theme();
                }
                self.ui.apply_theme();
                self.layout();
            }
            RESET | LARGER | SMALLER => {
                self.points = match action {
                    RESET => 13,
                    LARGER => (self.points + 1).min(24),
                    _ => (self.points - 1).max(9),
                };
                if let Err(e) = save_preferences(self.points) {
                    self.feedback(&e.to_string());
                }
                for v in self.tabs.iter().filter_map(|t| t.view.as_ref()) {
                    v.controller.SetZoomFactor(self.points as f64 / 13.)?;
                }
                self.ui.apply_theme();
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
    unsafe fn handle_message(&mut self, msg: &MSG) -> bool {
        match msg.message {
            options::OPTIONS_CHANGED => {
                let previous = self.ui.settings.suspend_tabs;
                self.ui.reload_settings();
                if let Err(e) = self.refresh_tiles() {
                    self.feedback(&e.to_string());
                }
                if self.ui.settings.suspend_tabs != previous {
                    self.update_memory_policy();
                }
                if self.tabs[self.active].view.is_none() {
                    self.tabs[self.active].draft = Some(value(self.ui.edit));
                    self.display();
                }
            }
            UPDATE => loop {
                let event = self.queue.events.borrow_mut().pop_front();
                if let Some(e) = event {
                    self.event(e);
                } else {
                    break;
                }
            },
            ACTION => {
                if let Err(e) = self.action(msg.wParam) {
                    self.feedback(&e.to_string());
                }
            }
            SWITCH => self.select(msg.wParam),
            CLOSE_INDEX => self.close(msg.wParam),
            MOVE_TAB => self.reorder(msg.wParam, msg.lParam as usize),
            options::ADD_SITE => {
                if let Some(site) = options::take_site() {
                    match library::save("Dial", &site).and_then(|_| self.refresh_tiles()) {
                        Ok(()) => self.layout(),
                        Err(error) => message(&error.to_string()),
                    }
                }
            }
            DIAL_OPEN => self.dial_action(msg.wParam, None),
            DIAL_CONTEXT => self.dial_action(msg.wParam, Some(msg.lParam)),
            LAYOUT => self.layout(),
            WM_TIMER if msg.hwnd == self.ui.frame && msg.wParam == memory::MEMORY_TIMER => {
                self.memory_tick()
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let action = shortcut(msg.wParam as u16).or_else(|| {
                    if msg.wParam != VK_RETURN as usize {
                        return None;
                    }
                    let focus = GetFocus();
                    if focus == self.ui.edit {
                        Some(GO)
                    } else if focus == self.ui.search {
                        Some(HOME_SEARCH)
                    } else {
                        None
                    }
                });
                let Some(action) = action else { return false };
                if let Err(e) = self.action(action) {
                    self.feedback(&e.to_string());
                }
            }
            _ => return false,
        }
        true
    }
}

// Win32 dispatches frame messages itself during the modal resize loop.
unsafe extern "system" fn resize_frame(
    hwnd: HWND,
    message: u32,
    wp: usize,
    lp: isize,
    id: usize,
    data: usize,
) -> isize {
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    if message == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(resize_frame), id);
    }
    let result = DefSubclassProc(hwnd, message, wp, lp);
    if matches!(message, WM_SIZE | WM_MOVE | WM_EXITSIZEMOVE) && IsIconic(hwnd) == 0 {
        let browser = &*(data as *const RefCell<Browser>);
        if let Ok(browser) = browser.try_borrow_mut() {
            if message == WM_MOVE {
                if let Some(view) = browser
                    .tabs
                    .get(browser.active)
                    .and_then(|t| t.view.as_ref())
                {
                    let _ = view.controller.NotifyParentWindowPositionChanged();
                }
            } else {
                browser.layout();
            }
        } else {
            PostMessageW(hwnd, LAYOUT, 0, 0);
        }
    }
    result
}

pub unsafe fn run(input: Option<String>) -> std::result::Result<(), String> {
    let (theme, points) = preferences();
    THEME.set(theme);
    let ui = Controls::new()?;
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
    let frame = b.ui.frame;
    // Keep the cell at this address until the frame subclass has been removed.
    let browser = RefCell::new(b);
    if windows_sys::Win32::UI::Shell::SetWindowSubclass(
        frame,
        Some(resize_frame),
        2,
        &browser as *const RefCell<Browser> as usize,
    ) == 0
    {
        let error = std::io::Error::last_os_error();
        DestroyWindow(frame);
        return Err(error.to_string());
    }
    ShowWindow(frame, SW_SHOW);
    {
        let mut b = browser.borrow_mut();
        b.ui.address_focus();
        if !restored
            && let Some(url) = input.or_else(|| b.ui.settings.start_url().map(str::to_owned))
        {
            b.navigate(0, url);
        }
    }
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
        if options::dialog_message(&msg) {
            continue;
        }
        if browser.borrow_mut().handle_message(&msg) {
            continue;
        }
        if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) && IsDialogMessageW(frame, &msg) != 0 {
            continue;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    windows_sys::Win32::UI::Shell::RemoveWindowSubclass(frame, Some(resize_frame), 2);
    let mut b = browser.into_inner();
    if library::restore_enabled()
        && let Err(e) = b.save_session()
    {
        message(&e.to_string());
    }
    b.tabs.clear();
    b.env = None;
    b.queue.events.borrow_mut().clear();
    let com = b.com;
    drop(b);
    if com {
        CoUninitialize();
    }
    Ok(())
}
