//! Reuse native buttons for the rows currently visible in the speed dial.
use super::*;
use crate::settings::Shortcut;
use std::cell::RefCell;

pub(super) const SCROLL: i32 = 95;
#[derive(Default)]
pub(super) struct Grid {
    buttons: RefCell<Vec<HWND>>,
    first: Cell<usize>,
}
impl Controls {
    fn links(&self) -> impl Iterator<Item = &Shortcut> {
        self.settings
            .shortcuts
            .iter()
            .filter(|s| !s.url.is_empty())
            .chain(&self.extra_tiles)
    }
    pub fn tile(&self, slot: usize) -> Option<&Shortcut> {
        let index = self.grid.first.get().checked_add(slot)?;
        let mut primary = self.settings.shortcuts.iter().filter(|s| !s.url.is_empty());
        let count = primary.clone().count();
        if index < count {
            primary.nth(index)
        } else {
            self.extra_tiles.get(index - count)
        }
    }
    pub(super) unsafe fn hide_grid(&self) {
        for &button in self.grid.buttons.borrow().iter() {
            ShowWindow(button, SW_HIDE);
        }
        ShowWindow(self.scroll, SW_HIDE);
    }
    pub(super) unsafe fn layout_grid(&self, left: i32, top: i32, width: i32, height: i32) {
        let s = |v: i32| v * self.dpi / 96;
        let gap = s(10);
        let columns = ((width + gap) / (s(130) + gap)).clamp(2, 7) as usize;
        let count = self.links().count();
        let card_height = s(72).min(height.max(s(32)));
        let pitch = card_height + gap;
        let visible_rows = ((height + gap) / pitch).max(1) as usize;
        let rows = count.div_ceil(columns);
        let mut info = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE,
            nMin: 0,
            nMax: rows.saturating_sub(1) as i32,
            nPage: visible_rows as u32,
            ..Default::default()
        };
        SetScrollInfo(self.scroll, SB_CTL, &info, 1);
        info.fMask = SIF_POS;
        GetScrollInfo(self.scroll, SB_CTL, &mut info);
        let needs_scroll = rows > visible_rows;
        ShowWindow(self.scroll, if needs_scroll { SW_SHOW } else { SW_HIDE });
        if needs_scroll {
            MoveWindow(
                self.scroll,
                left + width + s(4),
                top,
                s(16),
                height.max(1),
                1,
            );
        }
        let start = if needs_scroll {
            info.nPos.max(0) as usize * columns
        } else {
            0
        };
        self.grid.first.set(start);
        let mut buttons = self.grid.buttons.borrow_mut();
        let visible = count.saturating_sub(start).min(visible_rows * columns);
        let tile_width = (width - gap * (columns as i32 - 1)) / columns as i32;
        for slot in 0..visible {
            if buttons.len() == slot {
                let b = CreateWindowExW(
                    0,
                    w!("BUTTON"),
                    null(),
                    WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
                    0,
                    0,
                    0,
                    0,
                    self.frame,
                    (DIAL_BASE + slot) as _,
                    GetModuleHandleW(null()),
                    null(),
                );
                if b.is_null() {
                    break;
                }
                SendMessageW(b, WM_SETFONT, self.font as usize, 0);
                buttons.push(b);
            }
            let b = buttons[slot];
            let name = &self.tile(slot).unwrap().name;
            if value(b) != *name {
                title(b, name);
            }
            let x = left + (slot % columns) as i32 * (tile_width + gap);
            MoveWindow(
                b,
                x,
                top + (slot / columns) as i32 * pitch,
                tile_width,
                card_height,
                1,
            );
            let region = CreateRoundRectRgn(0, 0, tile_width + 1, card_height + 1, s(16), s(16));
            if SetWindowRgn(b, region, 1) == 0 {
                DeleteObject(region);
            }
            ShowWindow(b, SW_SHOW);
        }
        for &b in buttons.iter().skip(visible) {
            ShowWindow(b, SW_HIDE);
        }
    }
}
pub(super) unsafe fn scroll(hwnd: HWND, command: i32, delta: i32) {
    let bar = GetDlgItem(hwnd, SCROLL);
    let mut i = SCROLLINFO {
        cbSize: size_of::<SCROLLINFO>() as u32,
        fMask: SIF_ALL,
        ..Default::default()
    };
    if IsWindowVisible(bar) == 0 || GetScrollInfo(bar, SB_CTL, &mut i) == 0 {
        return;
    }
    let page = i.nPage as i32;
    i.nPos = match command {
        SB_LINEUP => i.nPos - 1,
        SB_LINEDOWN => i.nPos + 1,
        SB_PAGEUP => i.nPos - page,
        SB_PAGEDOWN => i.nPos + page,
        SB_THUMBTRACK | SB_THUMBPOSITION => i.nTrackPos,
        SB_TOP => 0,
        SB_BOTTOM => i.nMax,
        _ => i.nPos + delta,
    };
    i.fMask = SIF_POS;
    SetScrollInfo(bar, SB_CTL, &i, 1);
    PostMessageW(hwnd, LAYOUT, 0, 0);
}
pub(super) unsafe fn paint(item: &DRAWITEMSTRUCT) {
    let dc = item.hDC;
    let r = item.rcItem;
    let p = Palette::current();
    let saved = SaveDC(dc);
    let s = |v: i32| v * GetDpiForWindow(item.hwndItem) as i32 / 96;
    SelectObject(dc, GetStockObject(DC_PEN));
    SetDCPenColor(
        dc,
        if item.itemState & (ODS_FOCUS | ODS_SELECTED) != 0 {
            p.link
        } else {
            p.line
        },
    );
    SelectObject(dc, brush(dc, p.field));
    RoundRect(dc, 0, 0, r.right, r.bottom, s(16), s(16));
    let name = value(item.hwndItem);
    let colors = [
        rgb(56, 94, 130),
        rgb(95, 75, 126),
        rgb(50, 101, 83),
        rgb(137, 82, 61),
        rgb(69, 89, 145),
        rgb(126, 65, 92),
    ];
    let index = name.bytes().fold(0usize, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(b as usize)
    });
    let badge = colors[index % colors.len()];
    let mut icon = RECT {
        left: s(12),
        top: s(9),
        right: s(40),
        bottom: s(37),
    };
    SelectObject(dc, brush(dc, badge));
    SetDCPenColor(dc, badge);
    RoundRect(dc, icon.left, icon.top, icon.right, icon.bottom, s(9), s(9));
    SetBkMode(dc, TRANSPARENT as i32);
    SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as _);
    SetTextColor(dc, rgb(255, 255, 255));
    let initial: String = name
        .trim()
        .chars()
        .take(1)
        .flat_map(char::to_uppercase)
        .collect();
    DrawTextW(
        dc,
        wide(&initial).as_ptr(),
        -1,
        &mut icon,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SetTextColor(dc, p.ink);
    let mut label = RECT {
        left: s(12),
        right: r.right - s(8),
        top: icon.bottom,
        bottom: r.bottom - s(3),
    };
    DrawTextW(
        dc,
        wide(&name).as_ptr(),
        -1,
        &mut label,
        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
    RestoreDC(dc, saved);
}
