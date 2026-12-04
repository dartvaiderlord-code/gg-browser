//! All window handles and GDI calls stay on the UI thread. The callback only paints
//! or posts value-only events. Navigation state is owned by the outer message loop.
#![allow(unsafe_op_in_unsafe_fn)]
mod context;
mod reader;
use gg_browser::chrome::*;
use gg_browser::{
    address,
    document::{self, Document, Style},
    history::{HOME, History, Navigation},
    network,
};
use std::{
    ptr::{null, null_mut},
    sync::mpsc,
    time::Instant,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Controls::*, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*,
        },
    },
    core::w,
};

fn home() -> Document {
    Document {
        title: "Начальная страница".into(),
        ..Default::default()
    }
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
        self.ui.tab_label(index, &label, insert);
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
        let last = self.tabs.len() == 1;
        if last {
            self.create_tab(true);
        }
        let closed = self.tabs.remove(self.active);
        KillTimer(self.ui.frame, closed.id + 1);
        self.pending.retain(|(id, _, _)| *id != closed.id);
        SendMessageW(self.ui.tabs, TCM_DELETEITEM, self.active, 0);
        self.active = self.active.min(self.tabs.len() - 1);
        self.display();
        if last && let Some(url) = self.ui.settings.start_url().map(str::to_owned) {
            self.navigate(Navigation::Visit, url);
        }
    }
    unsafe fn display(&mut self) {
        let tab = &self.tabs[self.active];
        let start = tab.history.current() == HOME;
        self.ui.start_page(start);
        ShowWindow(self.ui.page, if start { SW_HIDE } else { SW_SHOW });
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
        if !start {
            reader::render(
                self.ui.page,
                &tab.doc,
                Palette::current(),
                self.points,
                false,
            );
        }
        title(
            self.ui.edit,
            if tab.address_draft == HOME {
                ""
            } else {
                &tab.address_draft
            },
        );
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
            BRAND => self.navigate(
                Navigation::Visit,
                self.ui.settings.start_url().unwrap_or(HOME).to_owned(),
            ),
            GO => match self.ui.settings.search.resolve(&value(self.ui.edit)) {
                Ok(url) => self.navigate(Navigation::Visit, url.into()),
                Err(e) => title(self.ui.status, &e),
            },
            options::OPTIONS => {
                if let Err(e) = options::show(&self.ui) {
                    message(&e);
                }
            }
            id if (options::DIAL_BASE..options::DIAL_BASE + 4).contains(&id) => self.navigate(
                Navigation::Visit,
                self.ui.settings.shortcuts[id - options::DIAL_BASE]
                    .url
                    .clone(),
            ),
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
                if let Some(url) = self.ui.settings.start_url().map(str::to_owned) {
                    self.navigate(Navigation::Visit, url);
                }
            }
            CLOSE_TAB => self.close_tab(),
            MODE_MENU => self.ui.mode_menu(),
            WEB_MODE | READER_MODE => {
                let url = self.tabs[self.active].history.current();
                if let Err(e) = choose_mode(Mode::Reader, id, Some(url).filter(|u| *u != HOME)) {
                    title(self.ui.status, &e.to_string());
                }
            }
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
                self.ui
                    .start_page(self.tabs[self.active].history.current() == HOME);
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

pub fn run(input: Option<String>) {
    unsafe {
        let (dark, points) = preferences();
        THEME.set(dark);
        let ui = match Controls::new(Mode::Reader) {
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
        reader::init(ui.page);
        for child in [ui.edit, ui.page, ui.query] {
            if let Err(e) = context::install(child, ui.frame) {
                message(&e);
                return;
            }
        }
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
        if let Some(input) = input.or_else(|| browser.ui.settings.start_url().map(str::to_owned)) {
            browser.navigate(Navigation::Visit, input);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if options::dialog_message(&msg) {
                continue;
            }
            match msg.message {
                options::OPTIONS_CHANGED => {
                    browser.ui.reload_settings();
                    if browser.tabs[browser.active].history.current() == HOME {
                        browser.tabs[browser.active].address_draft = value(browser.ui.edit);
                        browser.display();
                    }
                }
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
