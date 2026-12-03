//! Keep the native tab control's selection, keyboard handling, scrolling and accessibility.
use super::*;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};

pub(super) unsafe fn install(hwnd: HWND) -> Result<(), String> {
    if SetWindowSubclass(hwnd, Some(procedure), 1, 0) == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    _id: usize,
    _data: usize,
) -> isize {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            paint(hwnd, dc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_PRINTCLIENT => {
            paint(hwnd, wp as HDC);
            0
        }
        _ => DefSubclassProc(hwnd, msg, wp, lp),
    }
}

unsafe fn paint(hwnd: HWND, dc: HDC) {
    let saved = SaveDC(dc);
    let colors = Palette::current();
    let mut bounds = RECT::default();
    GetClientRect(hwnd, &mut bounds);
    FillRect(dc, &bounds, brush(dc, colors.rail));
    let scale = GetDpiForWindow(hwnd).max(96) as i32;
    let s = |n: i32| n * scale / 96;
    SelectObject(dc, SendMessageW(hwnd, WM_GETFONT, 0, 0) as _);
    SelectObject(dc, GetStockObject(NULL_PEN));
    SetBkMode(dc, TRANSPARENT as i32);
    let active = SendMessageW(hwnd, TCM_GETCURSEL, 0, 0);
    for i in 0..SendMessageW(hwnd, TCM_GETITEMCOUNT, 0, 0) {
        let mut rect = RECT::default();
        SendMessageW(
            hwnd,
            TCM_GETITEMRECT,
            i as usize,
            &mut rect as *mut _ as isize,
        );
        if rect.right <= 0 || rect.left >= bounds.right {
            continue;
        }
        rect.top = s(2);
        rect.bottom = bounds.bottom - s(2);
        InflateRect(&mut rect, -s(2), 0);
        if i == active {
            SelectObject(dc, brush(dc, colors.field));
            RoundRect(
                dc,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                s(12),
                s(12),
            );
            let marker = RECT {
                left: rect.left + s(10),
                right: rect.left + s(12),
                top: rect.top + s(8),
                bottom: rect.bottom - s(8),
            };
            FillRect(dc, &marker, brush(dc, colors.accent));
        }
        let mut buf = [0u16; 96];
        let mut tab = TCITEMW {
            mask: TCIF_TEXT,
            pszText: buf.as_mut_ptr(),
            cchTextMax: buf.len() as i32,
            ..Default::default()
        };
        SendMessageW(hwnd, TCM_GETITEMW, i as usize, &mut tab as *mut _ as isize);
        SetTextColor(
            dc,
            if i == active {
                colors.ink
            } else {
                colors.muted
            },
        );
        rect.left += s(19);
        rect.right -= s(9);
        DrawTextW(
            dc,
            buf.as_ptr(),
            -1,
            &mut rect,
            DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        if i == active && GetFocus() == hwnd {
            InflateRect(&mut rect, -2, -3);
            DrawFocusRect(dc, &rect);
        }
    }
    RestoreDC(dc, saved);
}
