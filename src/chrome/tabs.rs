//! The visible tabs are real Windows buttons, including each close target.
use super::*;
use std::cell::RefCell;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};

pub(super) const FIRST: usize = 256;
const INDEX: windows_sys::core::PCWSTR = w!("GG.TabIndex");
const SELECTED: windows_sys::core::PCWSTR = w!("GG.TabSelected");

#[derive(Default)]
pub(super) struct Strip {
    names: RefCell<Vec<String>>,
    buttons: RefCell<Vec<(HWND, HWND)>>,
    active: Cell<usize>,
    first: Cell<usize>,
}

impl Strip {
    pub(super) fn label(&self, i: usize, name: &str, insert: bool) {
        let mut names = self.names.borrow_mut();
        if insert {
            names.insert(i, name.to_owned());
        } else {
            names[i] = name.to_owned();
        }
    }

    pub(super) fn remove(&self, index: usize) {
        self.names.borrow_mut().remove(index);
    }

    pub(super) fn select(&self, index: usize) {
        self.active.set(index);
    }

    pub(super) fn move_tab(&self, from: usize, to: usize) {
        let mut names = self.names.borrow_mut();
        let name = names.remove(from);
        names.insert(to, name);
    }

    pub(super) unsafe fn layout(&self, ui: &Controls, width: i32) {
        let s = |v: i32| ui.scale(v);
        let names = self.names.borrow();
        let capacity = ((width - s(96)) / s(96)).max(1) as usize;
        let visible = names.len().min(capacity).min((DIAL_BASE - FIRST) / 2);
        let first = self
            .first
            .get()
            .min(names.len().saturating_sub(visible))
            .clamp(
                (self.active.get() + 1).saturating_sub(visible),
                self.active.get(),
            );
        self.first.set(first);
        let pitch = ((width - s(96)) / visible.max(1) as i32).clamp(s(96), s(218));
        let mut buttons = self.buttons.borrow_mut();
        for (slot, (i, name)) in names
            .iter()
            .enumerate()
            .skip(first)
            .take(visible)
            .enumerate()
        {
            if buttons.len() == slot {
                let id = FIRST + slot * 2;
                let close = button(ui.frame, "Закрыть вкладку", id + 1);
                let tab = button(ui.frame, "", id);
                if tab.is_null() || close.is_null() {
                    DestroyWindow(tab);
                    DestroyWindow(close);
                    break;
                }
                SendMessageW(tab, WM_SETFONT, ui.font as usize, 0);
                buttons.push((tab, close));
            }
            let (tab, close) = buttons[slot];
            let selected = i == self.active.get();
            for hwnd in [tab, close] {
                SetPropW(hwnd, INDEX, (i + 1) as _);
                if selected {
                    SetPropW(hwnd, SELECTED, 1usize as _);
                } else {
                    RemovePropW(hwnd, SELECTED);
                }
            }
            let text = if name.is_empty() {
                "Новая вкладка"
            } else {
                name
            };
            if value(tab) != text {
                title(tab, text);
                title(close, &format!("Закрыть вкладку «{text}»"));
            }
            let x = s(8) + slot as i32 * pitch;
            let body_width = pitch - s(31);
            place(tab, x, s(6), body_width, s(34), SWP_SHOWWINDOW);
            place(close, x + body_width, s(6), s(27), s(34), SWP_SHOWWINDOW);
        }
        for &(tab, close) in buttons.iter().skip(visible) {
            for hwnd in [tab, close] {
                RemovePropW(hwnd, HOT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE
                        | SWP_NOSIZE
                        | SWP_NOZORDER
                        | SWP_NOACTIVATE
                        | SWP_NOREDRAW
                        | SWP_HIDEWINDOW,
                );
            }
        }
        let x = s(8) + visible as i32 * pitch;
        place(ui.plus, x, s(7), s(32), s(32), 0);
        let visibility = if names.len() > visible {
            SWP_SHOWWINDOW
        } else {
            SWP_HIDEWINDOW
        };
        place(ui.overflow, width - s(39), s(7), s(32), s(32), visibility);
    }

    pub(super) unsafe fn menu(&self, ui: &Controls) {
        let menu = CreatePopupMenu();
        for (i, label) in self.names.borrow().iter().enumerate() {
            let flags = if i == self.active.get() {
                MF_CHECKED
            } else {
                MF_STRING
            };
            let text = wide(
                &label
                    .chars()
                    .take(72)
                    .collect::<String>()
                    .replace('&', "&&"),
            );
            AppendMenuW(menu, flags, i + 1, text.as_ptr());
        }
        if let Some(index) = popup(ui.frame, ui.overflow, menu).checked_sub(1) {
            PostMessageW(ui.frame, SWITCH, index, 0);
        }
    }
}

pub(super) unsafe fn index(hwnd: HWND) -> Option<usize> {
    (GetPropW(hwnd, INDEX) as usize).checked_sub(1)
}

pub(super) unsafe fn command(frame: HWND, control: HWND, id: usize) {
    if let Some(i) = index(control) {
        PostMessageW(frame, if id & 1 == 0 { SWITCH } else { CLOSE_INDEX }, i, 0);
    }
}

pub(super) unsafe fn paint(item: &DRAWITEMSTRUCT) {
    let dc = item.hDC;
    let p = Palette::current();
    let close = item.CtlID & 1 != 0;
    let selected = !GetPropW(item.hwndItem, SELECTED).is_null();
    let hwnd = item.hwndItem;
    let sibling = GetDlgItem(
        GetParent(hwnd),
        item.CtlID as i32 + if close { -1 } else { 1 },
    );
    let mut point = POINT::default();
    GetCursorPos(&mut point);
    let under_cursor = WindowFromPoint(point);
    let hot = under_cursor == hwnd;
    let group_hot = hot || under_cursor == sibling;
    let base = if selected {
        p.paper
    } else if group_hot {
        p.hover
    } else {
        p.rail
    };
    let mut r = item.rcItem;
    let scale = GetDpiForWindow(hwnd).max(96) as i32;
    let s = |n| n * scale / 96;
    let focused = item.itemState & ODS_FOCUS != 0 && item.itemState & ODS_NOFOCUSRECT == 0;
    FillRect(dc, &r, brush(dc, p.rail));
    if selected || group_hot {
        // Both non-overlapping child windows use the same outline in their local
        // coordinates. The DC clips each half so there is no rectangular seam.
        let mut shared = r;
        let mut neighbor = RECT::default();
        GetClientRect(sibling, &mut neighbor);
        if close {
            shared.left -= neighbor.right;
        } else {
            shared.right += neighbor.right;
        }
        rounded(dc, shared, s(13), base, None);
    }
    if close {
        let pressed = GetCapture() == hwnd || item.itemState & ODS_SELECTED != 0;
        let size = s(22);
        let left = (r.right - size) / 2 - s(1);
        let top = (r.bottom - size) / 2;
        r = RECT {
            left,
            top,
            right: left + size,
            bottom: top + size,
        };
        if hot || pressed || focused {
            rounded(
                dc,
                r,
                s(14),
                if selected && !pressed {
                    p.hover
                } else {
                    p.line
                },
                focused.then_some(p.accent),
            );
        }
        icon(
            dc,
            r,
            CLOSE_TAB,
            if hot || pressed { p.ink } else { p.muted },
        );
    } else {
        SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as _);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, if selected { p.ink } else { p.muted });
        r.left += s(12);
        r.right -= s(3);
        DrawTextW(
            dc,
            wide(&value(item.hwndItem)).as_ptr(),
            -1,
            &mut r,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    }
    if !close && focused {
        InflateRect(&mut r, -3, -3);
        DrawFocusRect(dc, &r);
    }
}

pub(super) unsafe fn pointer(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> Option<isize> {
    let i = index(hwnd)?;
    let frame = GetParent(hwnd);
    match msg {
        WM_MBUTTONUP => {
            PostMessageW(frame, CLOSE_INDEX, i, 0);
            Some(0)
        }
        WM_CONTEXTMENU => {
            let menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING, 1, w!("Закрыть вкладку"));
            AppendMenuW(menu, MF_STRING, 2, w!("Переместить влево"));
            AppendMenuW(menu, MF_STRING, 3, w!("Переместить вправо"));
            match popup(frame, hwnd, menu) {
                1 => {
                    PostMessageW(frame, CLOSE_INDEX, i, 0);
                }
                2 if i > 0 => {
                    PostMessageW(frame, MOVE_TAB, i, i as isize - 1);
                }
                3 => {
                    PostMessageW(frame, MOVE_TAB, i, i as isize + 1);
                }
                _ => {}
            }
            Some(0)
        }
        WM_LBUTTONUP if GetDlgCtrlID(hwnd) & 1 == 0 => {
            let mut point = POINT {
                x: lp as i16 as i32,
                y: (lp >> 16) as i16 as i32,
            };
            ClientToScreen(hwnd, &mut point);
            let target = WindowFromPoint(point);
            if GetParent(target) == frame
                && let Some(other) = index(target)
                && i != other
            {
                // Release the native button's mouse capture without emitting BN_CLICKED.
                DefSubclassProc(hwnd, WM_CANCELMODE, 0, 0);
                PostMessageW(frame, MOVE_TAB, i, other as isize);
                Some(0)
            } else {
                Some(DefSubclassProc(hwnd, msg, wp, lp))
            }
        }
        _ => None,
    }
}

pub(super) unsafe fn button(frame: HWND, label: &str, id: usize) -> HWND {
    let hwnd = child(
        frame,
        w!("BUTTON"),
        label,
        WS_TABSTOP | WS_CLIPSIBLINGS | BS_OWNERDRAW as u32,
        id,
    );
    SetWindowSubclass(hwnd, Some(button_proc), 1, 0);
    hwnd
}

const HOT: windows_sys::core::PCWSTR = w!("GG.Hover");
pub(super) unsafe fn hovered(hwnd: HWND) -> bool {
    !GetPropW(hwnd, HOT).is_null()
}
unsafe extern "system" fn button_proc(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    _: usize,
    _: usize,
) -> isize {
    let id = GetDlgCtrlID(hwnd) as usize;
    if id >= DIAL_BASE && GetPropW(hwnd, w!("GG.DialAdd")).is_null() {
        let signal = match msg {
            WM_CONTEXTMENU => Some(DIAL_CONTEXT),
            WM_MBUTTONUP => Some(DIAL_OPEN),
            _ => None,
        };
        if let Some(signal) = signal {
            PostMessageW(GetParent(hwnd), signal, id - DIAL_BASE, lp);
            return 0;
        }
    }
    let close = (FIRST..DIAL_BASE).contains(&id) && id & 1 != 0;
    if close || id == NEW_TAB {
        match msg {
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                SetCapture(hwnd);
                InvalidateRect(hwnd, null(), 0);
                return 0;
            }
            WM_LBUTTONUP if GetCapture() == hwnd => {
                ReleaseCapture();
                let point = POINT {
                    x: lp as i16 as i32,
                    y: (lp >> 16) as i16 as i32,
                };
                let mut bounds = RECT::default();
                GetClientRect(hwnd, &mut bounds);
                if PtInRect(&bounds, point) != 0 {
                    SendMessageW(GetParent(hwnd), WM_COMMAND, id, hwnd as isize);
                }
                return 0;
            }
            WM_CANCELMODE if GetCapture() == hwnd => {
                ReleaseCapture();
            }
            WM_CAPTURECHANGED => {
                InvalidateRect(hwnd, null(), 0);
            }
            _ => {}
        }
    }
    let hover_changed = match msg {
        WM_MOUSEMOVE if !hovered(hwnd) => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                ..Default::default()
            };
            TrackMouseEvent(&mut track);
            SetPropW(hwnd, HOT, 1usize as _);
            true
        }
        WM_MOUSELEAVE => {
            RemovePropW(hwnd, HOT);
            true
        }
        WM_NCDESTROY => {
            RemovePropW(hwnd, HOT);
            RemovePropW(hwnd, INDEX);
            RemovePropW(hwnd, SELECTED);
            RemovePropW(hwnd, w!("GG.DialAdd"));
            false
        }
        _ => false,
    };
    if hover_changed {
        InvalidateRect(hwnd, null(), 0);
        if index(hwnd).is_some() {
            let sibling = GetDlgItem(GetParent(hwnd), id as i32 + if close { -1 } else { 1 });
            InvalidateRect(sibling, null(), 0);
        }
    }
    pointer(hwnd, msg, wp, lp).unwrap_or_else(|| DefSubclassProc(hwnd, msg, wp, lp))
}
