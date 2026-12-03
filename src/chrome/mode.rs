use super::*;
use std::{io, process::Command};

pub const MODE_MENU: usize = 22;
pub const WEB_MODE: usize = 23;
pub const READER_MODE: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Web,
    Reader,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Web => "Веб ▾",
            Self::Reader => "Чтение ▾",
        }
    }

    fn file() -> io::Result<PathBuf> {
        preference_file()
            .map(|p| p.with_file_name("mode"))
            .ok_or_else(|| io::Error::other("LOCALAPPDATA"))
    }

    pub fn preferred() -> Self {
        match Self::file().and_then(std::fs::read_to_string).as_deref() {
            Ok("reader") => Self::Reader,
            _ => Self::Web,
        }
    }

    fn remember(self) -> io::Result<()> {
        let path = Self::file()?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(
            &tmp,
            if self == Self::Reader {
                "reader"
            } else {
                "web"
            },
        )?;
        std::fs::rename(tmp, path)
    }

    pub fn launch(self, url: Option<&str>) -> io::Result<()> {
        let name = match self {
            Self::Web => "gg-browser.exe",
            Self::Reader => "gg-reader.exe",
        };
        let path = std::env::current_exe()?.with_file_name(name);
        let mut cmd = Command::new(&path);
        if self == Self::Web {
            cmd.arg("--web");
        }
        cmd.args(url)
            .spawn()
            .map_err(|e| io::Error::new(e.kind(), format!("{} — {e}", path.display())))?;
        Ok(())
    }
}

pub fn choose_mode(current: Mode, id: usize, url: Option<&str>) -> io::Result<()> {
    let mode = if id == WEB_MODE {
        Mode::Web
    } else {
        Mode::Reader
    };
    if mode != current {
        mode.launch(url)?;
    }
    mode.remember()
}

pub fn message(text: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(text).as_ptr(),
            w!("GG Browser"),
            MB_ICONERROR,
        );
    }
}

impl Controls {
    pub unsafe fn mode_menu(&self) {
        let menu = CreatePopupMenu();
        for (mode, id, label) in [
            (Mode::Web, WEB_MODE, "Веб · WebView2"),
            (Mode::Reader, READER_MODE, "Чтение · Rust"),
        ] {
            AppendMenuW(
                menu,
                MF_STRING | if mode == self.mode { MF_CHECKED } else { 0 },
                id,
                wide(label).as_ptr(),
            );
        }
        let mut r = RECT::default();
        GetWindowRect(self.mode_button, &mut r);
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTALIGN,
            r.right,
            r.bottom,
            0,
            self.frame,
            null(),
        );
        DestroyMenu(menu);
        if id != 0 {
            PostMessageW(self.frame, ACTION, id as usize, 0);
        }
    }
}
