//! Small native vector icons with antialiased strokes and round caps.
use super::*;
use windows_sys::Win32::Graphics::GdiPlus::*;

pub(super) struct Session(usize);
impl Session {
    pub(super) unsafe fn new() -> Result<Self, String> {
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        let mut token = 0;
        if GdiplusStartup(&mut token, &input, null_mut()) != 0 {
            return Err("Не удалось инициализировать графику Windows".into());
        }
        std::result::Result::Ok(Self(token))
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        unsafe { GdiplusShutdown(self.0) };
    }
}

fn argb(color: u32) -> u32 {
    0xff00_0000 | ((color & 0xff) << 16) | (color & 0xff00) | (color >> 16)
}

struct Stroke {
    graphics: *mut GpGraphics,
    pen: *mut GpPen,
    x: f32,
    y: f32,
    unit: f32,
}
impl Stroke {
    unsafe fn new(dc: HDC, x: f32, y: f32, unit: f32, color: u32) -> Option<Self> {
        let mut graphics = null_mut();
        if GdipCreateFromHDC(dc, &mut graphics) != 0 {
            return None;
        }
        let mut pen = null_mut();
        if GdipCreatePen1(argb(color), unit * 1.35, UnitPixel, &mut pen) != 0 {
            GdipDeleteGraphics(graphics);
            return None;
        }
        GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
        GdipSetPixelOffsetMode(graphics, PixelOffsetModeHalf);
        GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapRound);
        GdipSetPenLineJoin(pen, LineJoinRound);
        Some(Self {
            graphics,
            pen,
            x,
            y,
            unit,
        })
    }

    unsafe fn lines(&self, shape: &[(f32, f32)]) {
        let mut points = [PointF::default(); 12];
        for (out, &(x, y)) in points.iter_mut().zip(shape) {
            *out = PointF {
                X: self.x + x * self.unit,
                Y: self.y + y * self.unit,
            };
        }
        GdipDrawLines(self.graphics, self.pen, points.as_ptr(), shape.len() as i32);
    }

    unsafe fn arc(&self, radius: f32, start: f32, sweep: f32) {
        let r = radius * self.unit;
        GdipDrawArc(
            self.graphics,
            self.pen,
            self.x - r,
            self.y - r,
            2. * r,
            2. * r,
            start,
            sweep,
        );
    }
}
impl Drop for Stroke {
    fn drop(&mut self) {
        unsafe {
            GdipDeletePen(self.pen);
            GdipDeleteGraphics(self.graphics);
        }
    }
}

pub(super) unsafe fn icon(dc: HDC, r: RECT, id: usize, color: u32) {
    let unit = (r.bottom - r.top) as f32 / if id == CLOSE_TAB { 25. } else { 30. };
    let x = (r.left + r.right) as f32 / 2.;
    let y = (r.top + r.bottom) as f32 / 2.;
    let Some(stroke) = Stroke::new(dc, x, y, unit, color) else {
        return;
    };
    match id {
        CLOSE_TAB => {
            stroke.lines(&[(-4., -4.), (4., 4.)]);
            stroke.lines(&[(4., -4.), (-4., 4.)]);
        }
        NEW_TAB | ADD_TILE => {
            stroke.lines(&[(-5., 0.), (5., 0.)]);
            stroke.lines(&[(0., -5.), (0., 5.)]);
        }
        MENU => {
            let mut fill = null_mut();
            if GdipCreateSolidFill(argb(color), &mut fill) == 0 {
                for dx in [-5., 0., 5.] {
                    GdipFillEllipse(
                        stroke.graphics,
                        fill.cast(),
                        x + (dx - 1.) * unit,
                        y - unit,
                        2. * unit,
                        2. * unit,
                    );
                }
                GdipDeleteBrush(fill.cast());
            }
        }
        OVERFLOW => stroke.lines(&[(-4.5, -2.), (0., 2.5), (4.5, -2.)]),
        BACK | FORWARD | GO | HOME_SEARCH => {
            let dir = if id == BACK { -1. } else { 1. };
            stroke.lines(&[(-5.5 * dir, 0.), (5.5 * dir, 0.)]);
            stroke.lines(&[(1., -4.5), (5.5, 0.), (1., 4.5)].map(|(x, y)| (x * dir, y)));
        }
        RELOAD => {
            stroke.arc(5., 28., 295.);
            stroke.lines(&[(4.8, -6.), (4.8, -2.4), (1.2, -2.4)]);
        }
        BRAND => stroke.lines(&[
            (-6., 0.),
            (0., -6.),
            (6., 0.),
            (4., 0.),
            (4., 6.),
            (-4., 6.),
            (-4., 0.),
            (-6., 0.),
        ]),
        STAR => stroke.lines(&[
            (0., -7.),
            (2., -2.),
            (7., -2.),
            (3., 1.),
            (4., 7.),
            (0., 4.),
            (-4., 7.),
            (-3., 1.),
            (-7., -2.),
            (-2., -2.),
            (0., -7.),
        ]),
        _ => {}
    }
}

pub(super) unsafe fn magnifier(dc: HDC, x: i32, y: i32, radius: i32, color: u32) {
    if let Some(stroke) = Stroke::new(dc, x as f32, y as f32, radius as f32 / 5., color) {
        stroke.arc(5., 0., 360.);
        stroke.lines(&[(3.6, 3.6), (7., 7.)]);
    }
}

pub(super) unsafe fn checkmark(dc: HDC, rect: RECT, color: u32) {
    let x = (rect.left + rect.right) as f32 / 2.;
    let y = (rect.top + rect.bottom) as f32 / 2.;
    let unit = (rect.bottom - rect.top) as f32 / 18.;
    if let Some(stroke) = Stroke::new(dc, x, y, unit, color) {
        stroke.lines(&[(-4.5, 0.), (-1.3, 3.), (4.6, -3.6)]);
    }
}
