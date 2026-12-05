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
pub const DIAL_CONTEXT: u32 = WM_APP + 42;
pub const DIAL_OPEN: u32 = WM_APP + 43;

pub enum TileLocation {
    Builtin(usize),
    Saved,
}

pub unsafe fn menu(frame: HWND, slot: usize, position: isize) -> usize {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return 0;
    }
    AppendMenuW(menu, MF_STRING, 1, w!("Открыть в новой вкладке"));
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, 2, w!("Убрать с экспресс-панели"));
    if position == -1 {
        return popup(frame, GetDlgItem(frame, (DIAL_BASE + slot) as i32), menu);
    }
    let x = position as i16 as i32;
    let y = (position >> 16) as i16 as i32;
    let command = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        x,
        y,
        0,
        frame,
        null(),
    );
    DestroyMenu(menu);
    command as usize
}

impl Controls {
    fn links(&self) -> impl Iterator<Item = &Shortcut> {
        self.settings
            .shortcuts
            .iter()
            .filter(|s| !s.url.is_empty())
            .chain(&self.extra_tiles)
    }
    pub fn tile(&self, slot: usize) -> Option<(&Shortcut, TileLocation)> {
        let index = self.grid.first.get().checked_add(slot)?;
        let mut primary = self
            .settings
            .shortcuts
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.url.is_empty());
        let count = primary.clone().count();
        if index < count {
            primary
                .nth(index)
                .map(|(i, item)| (item, TileLocation::Builtin(i)))
        } else {
            self.extra_tiles
                .get(index - count)
                .map(|item| (item, TileLocation::Saved))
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
        let gap = s(12);
        let columns = ((width + gap) / (s(111) + gap)).clamp(2, 7) as usize;
        let count = self.links().count() + 1;
        let card_height = s(88).min(height.max(s(32)));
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
        place(
            self.scroll,
            left + width + s(4),
            top,
            s(16),
            height.max(1),
            if needs_scroll {
                SWP_SHOWWINDOW
            } else {
                SWP_HIDEWINDOW
            },
        );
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
                let b = tabs::button(self.frame, "", DIAL_BASE + slot);
                if b.is_null() {
                    break;
                }
                SendMessageW(b, WM_SETFONT, self.font as usize, 0);
                buttons.push(b);
            }
            let b = buttons[slot];
            let link = self.tile(slot);
            let name = link
                .as_ref()
                .map_or("Добавить сайт", |(site, _)| site.name.as_str());
            if value(b) != name {
                title(b, name);
            }
            if link.is_none() {
                SetPropW(b, w!("GG.DialAdd"), 1usize as _);
            } else {
                RemovePropW(b, w!("GG.DialAdd"));
            }
            let x = left + (slot % columns) as i32 * (tile_width + gap);
            let mut old = RECT::default();
            GetClientRect(b, &mut old);
            place(
                b,
                x,
                top + (slot / columns) as i32 * pitch,
                tile_width,
                card_height,
                SWP_SHOWWINDOW,
            );
            if old.right != tile_width || old.bottom != card_height {
                let region =
                    CreateRoundRectRgn(0, 0, tile_width + 1, card_height + 1, s(22), s(22));
                if SetWindowRgn(b, region, 0) == 0 {
                    DeleteObject(region);
                }
            }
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
    let s = |v: i32| v * GetDpiForWindow(item.hwndItem).max(96) as i32 / 96;
    let hot = tabs::hovered(item.hwndItem) || item.itemState & ODS_SELECTED != 0;
    let focused = item.itemState & ODS_FOCUS != 0 && item.itemState & ODS_NOFOCUSRECT == 0;
    let add = !GetPropW(item.hwndItem, w!("GG.DialAdd")).is_null();
    let fill = if hot { p.hover } else { p.field };
    FillRect(dc, &r, brush(dc, fill));
    rounded(
        dc,
        r,
        s(22),
        fill,
        Some(if focused { p.accent } else { p.line }),
    );

    let name = value(item.hwndItem);
    let colors = [
        rgb(65, 86, 185),
        rgb(87, 62, 151),
        rgb(29, 113, 102),
        rgb(161, 59, 77),
        rgb(43, 95, 158),
        rgb(142, 79, 47),
    ];
    let index = name.bytes().fold(0usize, |hash, b| {
        hash.wrapping_mul(31).wrapping_add(b as usize)
    });
    let h = r.bottom - r.top;
    let center = r.right / 2;
    let size = s(33).min((h - s(28)).max(0));
    let top = ((h - size - s(26)) / 2).max(0);
    SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as _);
    SetBkMode(dc, TRANSPARENT as i32);
    if size >= s(14) {
        let mut badge = RECT {
            left: center - size / 2,
            right: center + size / 2,
            top,
            bottom: top + size,
        };
        if add {
            rounded(dc, badge, s(11), p.hover, None);
            icon(dc, badge, ADD_TILE, p.accent);
        } else {
            rounded(dc, badge, s(11), colors[index % colors.len()], None);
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
                &mut badge,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
    }
    SetTextColor(dc, if add { p.muted } else { p.ink });
    let mut label = RECT {
        left: s(6),
        right: r.right - s(6),
        top: if size < s(14) { 0 } else { top + size + s(5) },
        bottom: h - s(3),
    };
    DrawTextW(
        dc,
        wide(&name).as_ptr(),
        -1,
        &mut label,
        DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
}
