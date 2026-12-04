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
                // Create × first so it remains above the full-width tab in sibling z-order.
                let id = FIRST + slot * 2;
                let close = button(ui.frame, "Закрыть вкладку", id + 1);
                let tab = button(ui.frame, "", id);
                if tab.is_null() || close.is_null() {
                    DestroyWindow(tab);
                    DestroyWindow(close);
                    break;
                }
                SetWindowPos(close, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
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
            MoveWindow(tab, x, s(6), pitch - s(4), s(34), 1);
            MoveWindow(close, x + pitch - s(31), s(11), s(23), s(24), 1);
            ShowWindow(tab, SW_SHOW);
            ShowWindow(close, SW_SHOW);
        }
        for &(tab, close) in buttons.iter().skip(visible) {
            ShowWindow(tab, SW_HIDE);
            ShowWindow(close, SW_HIDE);
        }
        let x = s(8) + visible as i32 * pitch;
        MoveWindow(ui.plus, x, s(7), s(32), s(32), 1);
        MoveWindow(ui.overflow, width - s(39), s(7), s(32), s(32), 1);
        ShowWindow(
            ui.overflow,
            if names.len() > visible {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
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
    let hot = hovered(item.hwndItem) || item.itemState & ODS_SELECTED != 0;
    let body = GetDlgItem(GetParent(item.hwndItem), item.CtlID as i32 - 1);
    let base = if selected {
        p.paper
    } else if close && hovered(body) {
        p.hover
    } else {
        p.rail
    };
    let mut r = item.rcItem;
    FillRect(dc, &r, brush(dc, if close { base } else { p.rail }));
    if close {
        if hot {
            rounded(dc, r, 7, p.hover, None);
        }
        cross(dc, r, p.muted);
    } else {
        let s = |n| n * GetDpiForWindow(item.hwndItem).max(96) as i32 / 96;
        // Draw the whole background under the sibling close button.
        if selected || hot {
            rounded(dc, r, s(11), if selected { p.paper } else { p.hover }, None);
        }
        let state = RECT {
            left: s(10),
            right: s(14),
            top: r.bottom / 2 - s(2),
            bottom: r.bottom / 2 + s(2),
        };
        rounded(
            dc,
            state,
            s(4),
            if selected { p.accent } else { p.muted },
            None,
        );
        SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as _);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, if selected { p.ink } else { p.muted });
        r.left += s(22);
        r.right -= s(29);
        DrawTextW(
            dc,
            wide(&value(item.hwndItem)).as_ptr(),
            -1,
            &mut r,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    }
    if item.itemState & ODS_FOCUS != 0 && item.itemState & ODS_NOFOCUSRECT == 0 {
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
        if index(hwnd).is_some() && GetDlgCtrlID(hwnd) & 1 == 0 {
            let close = GetDlgItem(GetParent(hwnd), GetDlgCtrlID(hwnd) + 1);
            InvalidateRect(close, null(), 0);
        }
    }
    pointer(hwnd, msg, wp, lp).unwrap_or_else(|| DefSubclassProc(hwnd, msg, wp, lp))
}
