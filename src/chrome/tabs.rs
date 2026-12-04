//! Keep the native tab control's selection, keyboard handling, scrolling and accessibility.
use super::*;
use std::time::{Duration, Instant};
const TRANSITION: Duration = Duration::from_millis(150);
const TIMER: usize = 1;
#[derive(Clone, Copy)]
struct Slide {
    target: isize,
    offset: i32,
    since: Instant,
}
thread_local! {
    static ENABLED:Cell<bool>=const{Cell::new(true)};
    static SELECTED:Cell<isize>=const{Cell::new(-1)};
    static SLIDE:Cell<Option<Slide>>=const{Cell::new(None)};
}
pub(super) fn motion(enabled: bool) {
    ENABLED.set(enabled);
    if !enabled {
        SLIDE.set(None);
    }
}
fn offset() -> i32 {
    SLIDE.get().map_or(0, |s| {
        let remaining =
            (1.0 - s.since.elapsed().as_secs_f32() / TRANSITION.as_secs_f32()).clamp(0.0, 1.0);
        (s.offset as f32 * remaining.powi(3)).round() as i32
    })
}
unsafe fn bounds(hwnd: HWND, index: isize) -> Option<RECT> {
    let mut r = RECT::default();
    (index >= 0
        && SendMessageW(
            hwnd,
            TCM_GETITEMRECT,
            index as usize,
            &mut r as *mut _ as isize,
        ) != 0)
        .then_some(r)
}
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
        TCM_SETCURSEL => {
            let res = DefSubclassProc(hwnd, msg, wp, lp);
            let target = SendMessageW(hwnd, TCM_GETCURSEL, 0, 0);
            let previous = SELECTED.replace(target);
            if previous != target {
                let old_offset = offset();
                SLIDE.set(None);
                KillTimer(hwnd, TIMER);
                if ENABLED.get()
                    && let (Some(a), Some(b)) = (bounds(hwnd, previous), bounds(hwnd, target))
                {
                    SLIDE.set(Some(Slide {
                        target,
                        offset: a.left + old_offset - b.left,
                        since: Instant::now(),
                    }));
                    SetTimer(hwnd, TIMER, 16, None);
                }
                InvalidateRect(hwnd, null(), 0);
            }
            res
        }
        WM_TIMER if wp == TIMER => {
            if SLIDE.get().is_none_or(|s| s.since.elapsed() >= TRANSITION) {
                KillTimer(hwnd, TIMER);
                SLIDE.set(None);
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_NCDESTROY => {
            KillTimer(hwnd, TIMER);
            SELECTED.set(-1);
            SLIDE.set(None);
            DefSubclassProc(hwnd, msg, wp, lp)
        }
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
    if let Some(mut r) = self::bounds(hwnd, active) {
        let dx = if SLIDE.get().is_some_and(|s| s.target == active) {
            offset()
        } else {
            0
        };
        r.left += dx + s(2);
        r.right += dx - s(2);
        r.top = s(2);
        r.bottom = bounds.bottom - s(2);
        SelectObject(dc, brush(dc, colors.field));
        RoundRect(dc, r.left, r.top, r.right, r.bottom, s(12), s(12));
        let marker = RECT {
            left: r.left + s(10),
            right: r.left + s(12),
            top: r.top + s(8),
            bottom: r.bottom - s(8),
        };
        FillRect(dc, &marker, brush(dc, colors.accent));
    }
    let count = SendMessageW(hwnd, TCM_GETITEMCOUNT, 0, 0);
    // Off-screen tab labels need neither a text lookup nor a paint call.
    let mut first = 0;
    if self::bounds(hwnd, 0).is_some_and(|r| r.right <= 0) {
        let mut end = count;
        while first < end {
            let mid = first + (end - first) / 2;
            if self::bounds(hwnd, mid).is_some_and(|r| r.right <= 0) {
                first = mid + 1;
            } else {
                end = mid;
            }
        }
    }
    for i in first..count {
        let Some(mut rect) = self::bounds(hwnd, i) else {
            break;
        };
        if rect.left >= bounds.right {
            break;
        }
        rect.top = s(2);
        rect.bottom = bounds.bottom - s(2);
        InflateRect(&mut rect, -s(2), 0);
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
