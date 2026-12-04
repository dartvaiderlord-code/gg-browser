//! Decode a user-selected image with Windows codecs and retain one display bitmap.
use super::*;
use std::cell::RefCell;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use windows_sys::Win32::{
    Graphics::GdiPlus::{
        GdipCreateBitmapFromFile, GdipCreateHBITMAPFromBitmap, GdipDisposeImage,
        GdipGetImageHeight, GdipGetImageWidth, GdiplusShutdown, GdiplusStartup,
        GdiplusStartupInput,
    },
    UI::Controls::Dialogs::*,
};
struct Bitmap {
    handle: HBITMAP,
    width: u32,
    height: u32,
}
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.handle);
        }
    }
}
thread_local! { static CURRENT:RefCell<Option<Bitmap>>=const{RefCell::new(None)}; }
fn file() -> Result<PathBuf, String> {
    preference_file()
        .map(|p| p.with_file_name("dial-background.json"))
        .ok_or_else(|| "Папка профиля недоступна".into())
}
unsafe fn decode(path: &std::path::Path) -> Result<Bitmap, String> {
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut token = 0;
    let input = GdiplusStartupInput {
        GdiplusVersion: 1,
        ..Default::default()
    };
    if GdiplusStartup(&mut token, &input, null_mut()) != 0 {
        return Err("Не удалось запустить декодер Windows".into());
    }
    let mut image = null_mut();
    let mut bitmap = null_mut();
    let (mut width, mut height) = (0, 0);
    let ok = GdipCreateBitmapFromFile(path.as_ptr(), &mut image) == 0
        && GdipGetImageWidth(image.cast(), &mut width) == 0
        && GdipGetImageHeight(image.cast(), &mut height) == 0
        && width > 0
        && height > 0
        && u64::from(width) * u64::from(height) <= 40_000_000
        && GdipCreateHBITMAPFromBitmap(image, &mut bitmap, 0xff202020) == 0;
    if !image.is_null() {
        GdipDisposeImage(image.cast());
    }
    GdiplusShutdown(token);
    if ok {
        Ok(Bitmap {
            handle: bitmap,
            width,
            height,
        })
    } else {
        Err("Выберите изображение PNG, JPEG или BMP размером до 40 Мп".into())
    }
}
pub(super) unsafe fn load() {
    let image = file()
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|bytes| serde_json::from_slice::<PathBuf>(&bytes).ok())
        .and_then(|p| decode(&p).ok());
    CURRENT.replace(image);
}
pub(super) fn active() -> bool {
    CURRENT.with_borrow(|i| i.is_some())
}
pub unsafe fn change(frame: HWND, reset: bool) -> Result<(), String> {
    let target = file()?;
    if reset {
        match std::fs::remove_file(target) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
        CURRENT.replace(None);
    } else {
        let mut path = vec![0u16; 32768];
        let filter = wide("Изображения (*.jpg, *.jpeg, *.png, *.bmp)\0*.jpg;*.jpeg;*.png;*.bmp\0");
        let mut dialog = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: frame,
            lpstrFilter: filter.as_ptr(),
            lpstrFile: path.as_mut_ptr(),
            nMaxFile: path.len() as u32,
            Flags: OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER,
            ..Default::default()
        };
        if GetOpenFileNameW(&mut dialog) == 0 {
            return Ok(());
        }
        path.truncate(path.iter().position(|v| *v == 0).unwrap_or(path.len()));
        let path = PathBuf::from(std::ffi::OsString::from_wide(&path));
        let image = decode(&path)?;
        std::fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
        let tmp = target.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&tmp, serde_json::to_vec(&path).map_err(|e| e.to_string())?)
            .and_then(|_| std::fs::rename(tmp, target))
            .map_err(|e| e.to_string())?;
        CURRENT.replace(Some(image));
    }
    InvalidateRect(frame, null(), 1);
    Ok(())
}
pub(super) unsafe fn paint(dc: HDC, r: RECT, top: i32) {
    CURRENT.with_borrow(|current| {
        let Some(image) = current else { return };
        let (w, h) = (r.right, r.bottom - top);
        if w <= 0 || h <= 0 {
            return;
        }
        let ratio = (image.width as f64 / w as f64).min(image.height as f64 / h as f64);
        let (sw, sh) = (
            (w as f64 * ratio).round().max(1.) as i32,
            (h as f64 * ratio).round().max(1.) as i32,
        );
        let src = CreateCompatibleDC(dc);
        if src.is_null() {
            return;
        }
        let old = SelectObject(src, image.handle);
        let mode = SetStretchBltMode(dc, HALFTONE);
        StretchBlt(
            dc,
            0,
            top,
            w,
            h,
            src,
            (image.width as i32 - sw) / 2,
            (image.height as i32 - sh) / 2,
            sw,
            sh,
            SRCCOPY,
        );
        SetStretchBltMode(dc, mode);
        SelectObject(src, old);
        DeleteDC(src);
    });
}
