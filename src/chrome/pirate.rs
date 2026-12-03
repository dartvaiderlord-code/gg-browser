//! Draw the preset with GDI primitives so the flag also works without an emoji font.
use super::*;

pub(super) unsafe fn flag(dc: HDC, x: i32, y: i32, size: i32) {
    let at = |n| n * size / 48;
    let gold = rgb(218, 171, 90);
    let bone = rgb(249, 225, 181);
    SelectObject(dc, GetStockObject(DC_PEN));
    SetDCPenColor(dc, gold);
    MoveToEx(dc, x, y, null_mut());
    LineTo(dc, x, y + size);
    let points = [
        (2, 3),
        (15, 4),
        (31, 9),
        (45, 6),
        (42, 34),
        (30, 35),
        (14, 30),
        (2, 29),
    ]
    .map(|(a, b)| POINT {
        x: x + at(a),
        y: y + at(b),
    });
    SelectObject(dc, brush(dc, rgb(31, 25, 21)));
    Polygon(dc, points.as_ptr(), points.len() as i32);
    SetDCPenColor(dc, bone);
    SelectObject(dc, brush(dc, bone));
    Ellipse(dc, x + at(15), y + at(10), x + at(32), y + at(24));
    Rectangle(dc, x + at(20), y + at(20), x + at(27), y + at(26));
    for (a, b) in [(16, 29), (29, 16)] {
        MoveToEx(dc, x + at(a), y + at(26), null_mut());
        LineTo(dc, x + at(b), y + at(31));
    }
    SetDCPenColor(dc, rgb(37, 28, 22));
    SelectObject(dc, brush(dc, rgb(37, 28, 22)));
    for a in [18, 25] {
        Ellipse(dc, x + at(a), y + at(15), x + at(a + 4), y + at(19));
    }
}

pub(super) unsafe fn banner(item: &DRAWITEMSTRUCT) {
    let dc = item.hDC;
    let saved = SaveDC(dc);
    let r = item.rcItem;
    let p = Palette::current();
    let scale = GetDpiForWindow(item.hwndItem).max(96) as i32;
    let px = |n: i32| n * scale / 96;
    FillRect(dc, &r, brush(dc, p.paper));
    let pirate = THEME.get() == Theme::Pirate;
    let size = px(32);
    if pirate {
        flag(dc, r.left + px(3), (r.bottom - size) / 2, size);
    }
    let font = CreateFontW(
        -px(34),
        0,
        0,
        0,
        600,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        0,
        0,
        CLEARTYPE_QUALITY as u32,
        0,
        w!("Segoe UI"),
    );
    SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, p.ink);
    let mut area = RECT {
        left: if pirate { px(53) } else { 0 },
        ..r
    };
    let label = if pirate {
        "Каюта капитана"
    } else {
        "Новая вкладка"
    };
    DrawTextW(
        dc,
        wide(label).as_ptr(),
        -1,
        &mut area,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
    );
    RestoreDC(dc, saved);
    DeleteObject(font);
}
