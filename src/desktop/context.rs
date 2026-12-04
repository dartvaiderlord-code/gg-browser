//! Context actions for the reader, address bar and search form.
use super::*;
use std::cell::{Cell, RefCell};
thread_local! {
    static LINKS:RefCell<Vec<(i32,i32)>>=const{RefCell::new(Vec::new())};
    static PRESSED:Cell<Option<(i32,i32)>>=const{Cell::new(None)};
}
pub(super) fn set_links(doc: &Document) {
    LINKS.with_borrow_mut(|ranges| {
        ranges.clear();
        ranges.extend(
            doc.spans
                .iter()
                .filter(|s| matches!(s.style, Style::Link(_) | Style::Action(..)))
                .map(|s| (s.start, s.end)),
        );
        ranges.sort_unstable();
        let mut used = 0;
        for i in 0..ranges.len() {
            let (start, end) = ranges[i];
            if used > 0 && ranges[used - 1].1 > start {
                ranges[used - 1].1 = ranges[used - 1].1.max(end);
            } else {
                ranges[used] = (start, end);
                used += 1;
            }
        }
        ranges.truncate(used);
    });
    PRESSED.set(None);
}
unsafe fn link_range(hwnd: HWND, pt: POINT) -> Option<(i32, i32)> {
    let pos = character(hwnd, pt)?;
    LINKS.with_borrow(|ranges| {
        let i = ranges.partition_point(|r| r.1 <= pos);
        ranges.get(i).copied().filter(|r| r.0 <= pos)
    })
}
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};

pub(super) unsafe fn install(child: HWND, parent: HWND) -> Result<(), String> {
    if SetWindowSubclass(child, Some(callback), 1, parent as usize) == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

fn point(lp: isize) -> POINT {
    POINT {
        x: lp as i16 as i32,
        y: (lp >> 16) as i16 as i32,
    }
}

unsafe fn character(hwnd: HWND, pt: POINT) -> Option<i32> {
    let index = SendMessageW(hwnd, EM_CHARFROMPOS, 0, &pt as *const _ as isize) as i32;
    if index < 0 {
        return None;
    }
    let position = |i: i32| {
        let mut p = POINT::default();
        SendMessageW(hwnd, EM_POSFROMCHAR, &mut p as *mut _ as usize, i as isize);
        p
    };
    [index, index - 1]
        .into_iter()
        .filter(|&i| i >= 0)
        .find(|&index| {
            let left = position(index);
            let right = position(index + 1);
            let end = if right.y == left.y {
                right.x
            } else {
                left.x + 12
            };
            pt.x >= left.x.min(end)
                && pt.x < left.x.max(end)
                && pt.y >= left.y
                && pt.y < left.y + GetDpiForWindow(hwnd) as i32 / 2
        })
}

unsafe extern "system" fn callback(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    _id: usize,
    parent: usize,
) -> isize {
    match msg {
        WM_SETCURSOR if GetDlgCtrlID(hwnd) == 8 && lp as u16 == HTCLIENT as u16 => {
            let mut pt = POINT::default();
            GetCursorPos(&mut pt);
            ScreenToClient(hwnd, &mut pt);
            if link_range(hwnd, pt).is_some() {
                SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                return 1;
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        WM_LBUTTONDOWN if GetDlgCtrlID(hwnd) == 8 => {
            PRESSED.set(link_range(hwnd, point(lp)));
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        WM_LBUTTONUP if GetDlgCtrlID(hwnd) == 8 => {
            let pressed = PRESSED.take();
            let res = DefSubclassProc(hwnd, msg, wp, lp);
            if let Some(range) = pressed
                && link_range(hwnd, point(lp)) == Some(range)
            {
                let (mut a, mut b) = (0u32, 0u32);
                SendMessageW(
                    hwnd,
                    EM_GETSEL,
                    &mut a as *mut _ as usize,
                    &mut b as *mut _ as isize,
                );
                if a == b
                    && let Some(pos) = character(hwnd, point(lp))
                {
                    PostMessageW(parent as HWND, LINK, pos as usize, 0);
                }
            }
            res
        }
        WM_COPY if GetDlgCtrlID(hwnd) == 8 => {
            if !copy_selection(hwnd, parent as HWND) {
                title(GetDlgItem(parent as HWND, 9), "Буфер обмена недоступен");
            }
            0
        }
        WM_CONTEXTMENU => {
            PostMessageW(parent as HWND, CONTEXT, hwnd as usize, lp);
            0
        }
        WM_RBUTTONUP => {
            let mut pt = point(lp);
            ClientToScreen(hwnd, &mut pt);
            let coords = (pt.x as u16 as isize) | ((pt.y as u16 as isize) << 16);
            PostMessageW(parent as HWND, CONTEXT, hwnd as usize, coords);
            0
        }
        WM_MBUTTONDOWN if GetDlgCtrlID(hwnd) == 8 => 0,
        WM_MBUTTONUP if GetDlgCtrlID(hwnd) == 8 => {
            if let Some(pos) = character(hwnd, point(lp)) {
                PostMessageW(parent as HWND, BACKGROUND, pos as usize, 0);
            }
            0
        }
        _ => DefSubclassProc(hwnd, msg, wp, lp),
    }
}

// Write plain UTF-16 to the clipboard directly. Rich Edit's default copy can
// depend on an OLE clipboard host, whereas all editable fields accept CF_UNICODETEXT.
unsafe fn copy_selection(page: HWND, owner: HWND) -> bool {
    use windows_sys::Win32::System::{DataExchange::*, Memory::*};
    let mut start = 0u32;
    let mut end = 0u32;
    SendMessageW(
        page,
        EM_GETSEL,
        &mut start as *mut _ as usize,
        &mut end as *mut _ as isize,
    );
    if end <= start {
        return true;
    }
    // Reserve space for CRLF expansion as well as the terminating NUL.
    let size = ((end - start) as usize * 2 + 1) * size_of::<u16>();
    let mem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size);
    if mem.is_null() {
        return false;
    }
    let ptr = GlobalLock(mem);
    if ptr.is_null() {
        GlobalFree(mem);
        return false;
    }
    let length = SendMessageW(page, WM_USER + 62, 0, ptr as isize); // EM_GETSELTEXT
    GlobalUnlock(mem);
    if length <= 0 || OpenClipboard(owner) == 0 {
        GlobalFree(mem);
        return false;
    }
    let transferred = EmptyClipboard() != 0 && !SetClipboardData(13, mem).is_null();
    CloseClipboard();
    if !transferred {
        GlobalFree(mem);
    }
    transferred
}

impl Browser {
    pub(super) fn link_at(&self, pos: i32) -> Option<(String, i32, i32)> {
        self.tabs[self.active]
            .doc
            .spans
            .iter()
            .find_map(|s| match &s.style {
                Style::Link(url) | Style::Action(_, Some(url)) if pos >= s.start && pos < s.end => {
                    Some((url.to_string(), s.start, s.end))
                }
                _ => None,
            })
    }

    pub(super) unsafe fn link_in_tab(&mut self, pos: i32) {
        if let Some((url, ..)) = self.link_at(pos) {
            let i = self.create_tab(true);
            self.navigate_at(i, Navigation::Visit, url);
        }
    }

    pub(super) unsafe fn context(&mut self, child: HWND, coords: isize) {
        if ![self.ui.page, self.ui.edit, self.ui.query].contains(&child) {
            return;
        }
        let mut pt = point(coords);
        let mut start = 0u32;
        let mut end = 0u32;
        SendMessageW(
            child,
            EM_GETSEL,
            &mut start as *mut _ as usize,
            &mut end as *mut _ as isize,
        );
        let pos = if coords == -1 {
            let mut area = RECT::default();
            GetWindowRect(child, &mut area);
            pt = POINT {
                x: area.left + 16,
                y: area.top + 16,
            };
            Some(start as i32)
        } else {
            let mut local = pt;
            ScreenToClient(child, &mut local);
            if child == self.ui.page {
                character(child, local)
            } else {
                None
            }
        };
        let link = pos
            .filter(|_| child == self.ui.page)
            .and_then(|p| self.link_at(p));
        let target = link.as_ref().map(|l| l.0.clone()).or_else(|| {
            if child == self.ui.edit {
                address(&value(child)).ok().map(Into::into)
            } else {
                None
            }
        });
        let menu = CreatePopupMenu();
        for (id, label, enabled) in [
            (1, "Копировать", start != end || link.is_some()),
            (2, "Открыть в новой вкладке", target.is_some()),
            (3, "Вставить", child != self.ui.page),
            (4, "Открыть в новом окне", target.is_some()),
            (5, "Выделить всё", true),
        ] {
            AppendMenuW(
                menu,
                if enabled { MF_STRING } else { MF_GRAYED },
                id,
                wide(label).as_ptr(),
            );
        }
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            self.ui.frame,
            null(),
        );
        DestroyMenu(menu);
        match choice {
            1 => {
                if start == end
                    && let Some((_, a, b)) = link
                {
                    reader::select(child, a, b);
                }
                SendMessageW(child, WM_COPY, 0, 0);
            }
            2 => {
                if let Some(url) = target {
                    let i = self.create_tab(true);
                    self.navigate_at(i, Navigation::Visit, url);
                }
            }
            3 => {
                SendMessageW(child, WM_PASTE, 0, 0);
            }
            4 => {
                if let Some(url) = target
                    && let Err(e) = std::env::current_exe()
                        .and_then(|exe| std::process::Command::new(exe).arg(url).spawn())
                {
                    title(self.ui.status, &e.to_string());
                }
            }
            5 => reader::select(child, 0, -1),
            _ => {}
        }
    }
}
