#![cfg(windows)]
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    process::{Child, Command},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

struct App(Child);
impl Drop for App {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[track_caller]
fn wait_for<T>(mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the Windows UI"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

fn text(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let mut count = 0;
    unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_GETTEXT,
            buf.len(),
            buf.as_mut_ptr() as LPARAM,
            SMTO_ABORTIFHUNG,
            1000,
            &mut count,
        );
    }
    String::from_utf16_lossy(&buf[..count])
}

fn browser_exe() -> std::path::PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("gg-browser.exe")
}

unsafe fn find_window(
    class: windows_sys::core::PCWSTR,
    pid: Option<u32>,
    caption: &str,
) -> Option<HWND> {
    unsafe {
        let mut previous = null_mut();
        loop {
            let hwnd = FindWindowExW(null_mut(), previous, class, null());
            if hwnd.is_null() {
                return None;
            }
            let mut owner = 0;
            GetWindowThreadProcessId(hwnd, &mut owner);
            if pid.is_none_or(|pid| pid == owner) && text(hwnd).contains(caption) {
                return Some(hwnd);
            }
            previous = hwnd;
        }
    }
}

#[test]
#[ignore = "requires Microsoft Edge WebView2 Runtime; executed on native Windows CI"]
fn webview2_navigation() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let pages = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(AtomicUsize::new(0));
    let heartbeat = Arc::new(AtomicUsize::new(0));
    let heartbeat_queries = heartbeat.clone();
    let received_pages = pages.clone();
    let observed = requests.clone();
    thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            let observed = observed.clone();
            let received_pages = received_pages.clone();
            let heartbeat_queries = heartbeat_queries.clone();
            thread::spawn(move || {
                let mut socket = socket;
                let mut lines = BufReader::new(&socket).lines();
                let Some(Ok(request)) = lines.next() else {
                    return;
                };
                for line in lines {
                    if line.unwrap_or_default().is_empty() {
                        break;
                    }
                }
                let (mime, body) = if request.starts_with("GET /ad.js ") {
                    observed.fetch_add(1, Ordering::SeqCst);
                    ("text/javascript", "window.adAssetRan=true")
                } else if request.starts_with("GET /heartbeat ") {
                    heartbeat_queries.fetch_add(1, Ordering::SeqCst);
                    (
                        "text/html",
                        "<title>Pulse 0</title><script>let beat=0;setInterval(()=>document.title='Pulse '+(++beat),250)</script>",
                    )
                } else {
                    received_pages.fetch_add(1, Ordering::SeqCst);
                    (
                        "text/html",
                        r#"<title>Page loaded</title><style>#grid{display:grid}</style><div id=grid></div><canvas id=c></canvas><script>
                    if (getComputedStyle(grid).display==='grid' && c.getContext('2d')) {
                        const ad = document.createElement('script');
                        ad.onload = () => document.title = window.adAssetRan ? 'Ad allowed' : 'Missing script';
                        ad.onerror = () => document.title = 'Ad blocked';
                        ad.src = 'http://localhost:' + location.port + '/ad.js';
                        document.head.append(ad);
                    }
                    </script>"#,
                    )
                };
                let _ = write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    let dir = std::env::temp_dir().join(format!("gg-web-runtime-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let profile = dir.join("GG Browser");
    std::fs::create_dir_all(&profile).unwrap();
    // Two real loopback origins exercise matching, the WebView2 callback and live preferences.
    std::fs::write(profile.join("adblock.txt"), "localhost\n").unwrap();
    let mut app = App(Command::new(browser_exe())
        .arg("--web")
        .env("LOCALAPPDATA", &dir)
        .spawn()
        .unwrap());
    unsafe {
        let frame = wait_for(|| find_window(w!("GGWebWindow"), Some(app.0.id()), "Новая вкладка"));
        let edit = GetDlgItem(frame, 7);
        let url: Vec<u16> = url.encode_utf16().chain([0]).collect();
        SendMessageW(edit, WM_SETTEXT, 0, url.as_ptr() as LPARAM);
        SendMessageW(GetDlgItem(frame, 5), BM_CLICK, 0, 0);
        let wait_title = |expected: &str| {
            let until = Instant::now() + Duration::from_secs(90);
            while !text(frame).contains(expected) {
                if Instant::now() >= until {
                    let diagnostic = format!(
                        "Expected {expected}, title={}, status={}, pages={}, ad requests={}",
                        text(frame),
                        text(GetDlgItem(frame, 9)),
                        pages.load(Ordering::SeqCst),
                        requests.load(Ordering::SeqCst)
                    );
                    eprintln!("::error::{diagnostic}");
                    panic!("{diagnostic}");
                }
                thread::sleep(Duration::from_millis(100));
            }
        };
        wait_title("Ad blocked");
        assert_eq!(requests.load(Ordering::SeqCst), 0);
        assert!(dir.join("GG Browser/WebView2").exists());
        PostMessageW(
            frame,
            gg_browser::chrome::ACTION,
            gg_browser::chrome::options::OPTIONS,
            0,
        );
        let page = wait_for(|| {
            let page = FindWindowExW(frame, null_mut(), w!("GGBrowserSettings"), null());
            (IsWindowVisible(page) != 0).then_some(page)
        });
        assert_eq!(text(GetDlgItem(frame, 7)), "gg://settings");
        assert!(GetDlgItem(page, 110).is_null());
        SendMessageW(GetDlgItem(page, 104), BM_CLICK, 0, 0);
        SendMessageW(GetDlgItem(page, IDOK), BM_CLICK, 0, 0);
        wait_for(|| (text(GetDlgItem(page, 122)) == "Настройки сохранены").then_some(()));
        SendMessageW(GetDlgItem(frame, 259), BM_CLICK, 0, 0);
        wait_for(|| {
            (IsWindowVisible(page) == 0 && text(frame).contains("Ad blocked")).then_some(())
        });
        SendMessageW(GetDlgItem(frame, 4), BM_CLICK, 0, 0);
        wait_title("Ad allowed");
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        SendMessageW(GetDlgItem(frame, 16), BM_CLICK, 0, 0);
        wait_for(|| (text(GetDlgItem(frame, 258)) == "Новая вкладка").then_some(()));
        assert!(text(frame).contains("Ad allowed"));
        SendMessageW(GetDlgItem(frame, 259), BM_CLICK, 0, 0);
        wait_for(|| (IsWindowVisible(GetDlgItem(frame, 258)) == 0).then_some(()));
        assert!(text(frame).contains("Ad allowed"));
        use gg_browser::chrome::{ACTION, REOPEN, RESTORE_SESSION, SAVE_BOOKMARK, SAVE_TILE};
        for (command, folder) in [(SAVE_TILE, "Dial"), (SAVE_BOOKMARK, "Bookmarks")] {
            PostMessageW(frame, ACTION, command, 0);
            let dir = profile.join(folder);
            wait_for(|| {
                std::fs::read_dir(&dir).ok()?.find_map(|f| {
                    let p = f.ok()?.path();
                    (p.extension()?.to_str()? == "json").then_some(())
                })
            });
        }
        PostMessageW(frame, ACTION, RESTORE_SESSION, 0);
        SendMessageW(GetDlgItem(frame, 257), BM_CLICK, 0, 0);
        wait_for(|| text(frame).contains("Новая вкладка").then_some(()));
        PostMessageW(frame, ACTION, REOPEN, 0);
        wait_title("Ad allowed");
        // Close the empty placeholder left after the last original tab was closed.
        SendMessageW(GetDlgItem(frame, 257), BM_CLICK, 0, 0);
        wait_for(|| {
            text(GetDlgItem(frame, 256))
                .contains("Ad allowed")
                .then_some(())
        });
        // A quiet background page stops running timers, then resumes with its live state.
        SendMessageW(GetDlgItem(frame, 16), BM_CLICK, 0, 0);
        let tab = wait_for(|| {
            let tab = GetDlgItem(frame, 258);
            (text(tab) == "Новая вкладка").then_some(tab)
        });
        SendMessageW(tab, BM_CLICK, 0, 0);
        wait_for(|| text(frame).contains("Новая вкладка").then_some(()));
        let heartbeat_url = format!(
            "{}heartbeat",
            String::from_utf16_lossy(&url[..url.len() - 1])
        );
        let heartbeat_url: Vec<u16> = heartbeat_url.encode_utf16().chain([0]).collect();
        SendMessageW(edit, WM_SETTEXT, 0, heartbeat_url.as_ptr() as LPARAM);
        SendMessageW(GetDlgItem(frame, 5), BM_CLICK, 0, 0);
        wait_title("Pulse 1");
        SendMessageW(GetDlgItem(frame, 256), BM_CLICK, 0, 0);
        wait_title("Ad allowed");
        thread::sleep(Duration::from_secs(33));
        let paused = text(tab);
        thread::sleep(Duration::from_secs(3));
        assert_eq!(text(tab), paused, "hidden page timers should be suspended");
        SendMessageW(tab, BM_CLICK, 0, 0);
        wait_for(|| (text(tab) != paused && text(tab).starts_with("Pulse")).then_some(()));
        assert_eq!(
            heartbeat.load(Ordering::SeqCst),
            1,
            "resume keeps the document"
        );
        // A confirmed manual unload releases the controller and reloads the address on demand.
        SendMessageW(GetDlgItem(frame, 256), BM_CLICK, 0, 0);
        wait_title("Ad allowed");
        PostMessageW(frame, ACTION, gg_browser::chrome::DISCARD_BACKGROUND, 0);
        let confirm = wait_for(|| find_window(w!("#32770"), Some(app.0.id()), "Выгрузить фоновые"));
        PostMessageW(confirm, WM_COMMAND, IDOK as usize, 0);
        wait_for(|| {
            text(GetDlgItem(frame, 9))
                .starts_with("Выгружено")
                .then_some(())
        });
        assert_eq!(heartbeat.load(Ordering::SeqCst), 1);
        SendMessageW(tab, BM_CLICK, 0, 0);
        wait_for(|| (heartbeat.load(Ordering::SeqCst) == 2).then_some(()));
        PostMessageW(frame, WM_CLOSE, 0, 0);
    }
    wait_for(|| app.0.try_wait().unwrap());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn closes_inactive_middle_tab_and_adds_site_from_panel() {
    use gg_browser::chrome::{MOVE_TAB, options::DIAL_BASE};
    let dir = std::env::temp_dir().join(format!("gg-tabs-{}", std::process::id()));
    let profile = dir.join("GG Browser");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(profile.join("mode"), "reader").unwrap();
    std::fs::write(profile.join("restore-web"), "1").unwrap();
    std::fs::write(
        profile.join("web-session.json"),
        r#"[2,[["https://example.org/a","First"],["https://example.org/b","Middle"],["",""]]]"#,
    )
    .unwrap();
    let mut app = App(Command::new(browser_exe())
        .env("LOCALAPPDATA", &dir)
        .spawn()
        .unwrap());
    unsafe {
        let frame = wait_for(|| find_window(w!("GGWebWindow"), Some(app.0.id()), "Новая вкладка"));
        wait_for(|| (text(GetDlgItem(frame, 258)) == "Middle").then_some(()));
        let edit = GetDlgItem(frame, 7);
        SendMessageW(edit, WM_SETTEXT, 0, w!("draft address") as LPARAM);
        SendMessageW(GetDlgItem(frame, 259), BM_CLICK, 0, 0);
        wait_for(|| (text(GetDlgItem(frame, 258)) == "Новая вкладка").then_some(()));
        assert!(text(frame).starts_with("Новая вкладка"));
        assert_eq!(text(edit), "draft address");
        PostMessageW(frame, MOVE_TAB, 1, 0);
        wait_for(|| (text(GetDlgItem(frame, 256)) == "Новая вкладка").then_some(()));
        SendMessageW(GetDlgItem(frame, 258), WM_MBUTTONUP, 0, 0);
        wait_for(|| (IsWindowVisible(GetDlgItem(frame, 258)) == 0).then_some(()));
        // The mouse path for + keeps both the selected tab and the address draft.
        let plus = GetDlgItem(frame, 16);
        let at_center = 16 | (16 << 16);
        SendMessageW(plus, WM_LBUTTONDOWN, 1, at_center);
        SendMessageW(plus, WM_LBUTTONUP, 0, at_center);
        wait_for(|| (IsWindowVisible(GetDlgItem(frame, 258)) != 0).then_some(()));
        assert!(!GetPropW(GetDlgItem(frame, 256), w!("GG.TabSelected")).is_null());
        assert_eq!(text(edit), "draft address");
        let add = (DIAL_BASE + 5) as i32;
        wait_for(|| (text(GetDlgItem(frame, add)) == "Добавить сайт").then_some(()));
        SendMessageW(GetDlgItem(frame, add), BM_CLICK, 0, 0);
        let dialog = wait_for(|| find_window(w!("GGAddSite"), Some(app.0.id()), "Добавить сайт"));
        SendMessageW(
            GetDlgItem(dialog, 130),
            WM_SETTEXT,
            0,
            w!("https://example.org") as LPARAM,
        );
        SendMessageW(
            GetDlgItem(dialog, 131),
            WM_SETTEXT,
            0,
            w!("Example") as LPARAM,
        );
        SendMessageW(GetDlgItem(dialog, IDOK), BM_CLICK, 0, 0);
        wait_for(|| (text(GetDlgItem(frame, add)) == "Example").then_some(()));
        assert!(!profile.join("WebView2").exists());

        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::{
            Foundation::FreeLibrary,
            System::LibraryLoader::{LOAD_LIBRARY_AS_DATAFILE, LoadLibraryExW},
        };
        let exe: Vec<_> = browser_exe().as_os_str().encode_wide().chain([0]).collect();
        let module = LoadLibraryExW(exe.as_ptr(), null_mut(), LOAD_LIBRARY_AS_DATAFILE);
        assert!(!module.is_null());
        let icon = LoadImageW(module, 101usize as _, IMAGE_ICON, 32, 32, 0);
        assert!(!icon.is_null());
        DestroyIcon(icon);
        FreeLibrary(module);
        let first_tile = GetDlgItem(frame, DIAL_BASE as i32);
        SendMessageW(first_tile, WM_MBUTTONUP, 0, 0);
        wait_for(|| (text(GetDlgItem(frame, 260)) == "ya.ru").then_some(()));
        assert_eq!(text(edit), "draft address");
        assert!(!profile.join("WebView2").exists());
        SendMessageW(GetDlgItem(frame, 261), BM_CLICK, 0, 0);
        wait_for(|| (IsWindowVisible(GetDlgItem(frame, 260)) == 0).then_some(()));

        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(frame).max(96) as i32;
        let scale = |pixels| pixels * dpi / 96;
        SetWindowPos(
            frame,
            null_mut(),
            0,
            0,
            scale(840),
            scale(520),
            SWP_NOMOVE | SWP_NOZORDER,
        );
        for _ in 0..4 {
            PostMessageW(
                frame,
                gg_browser::chrome::ACTION,
                gg_browser::chrome::NEW_TAB,
                0,
            );
        }
        let overflow = GetDlgItem(frame, 19);
        wait_for(|| (IsWindowVisible(GetDlgItem(frame, 266)) != 0).then_some(()));
        for width in [550, 840, 550, 840] {
            SetWindowPos(
                frame,
                null_mut(),
                0,
                0,
                scale(width),
                scale(520),
                SWP_NOMOVE | SWP_NOZORDER,
            );
            wait_for(|| ((IsWindowVisible(overflow) != 0) == (width == 550)).then_some(()));
            let mut selected = 0;
            for slot in 0..6 {
                let body = GetDlgItem(frame, 256 + slot * 2);
                if IsWindowVisible(body) == 0 {
                    break;
                }
                let close = GetDlgItem(frame, 257 + slot * 2);
                let mut left = windows_sys::Win32::Foundation::RECT::default();
                let mut right = left;
                assert_ne!(GetWindowRect(body, &mut left), 0);
                assert_ne!(GetWindowRect(close, &mut right), 0);
                assert_eq!(left.right, right.left);
                selected += (!GetPropW(body, w!("GG.TabSelected")).is_null()) as usize;
            }
            assert_eq!(selected, 1);
        }
        PostMessageW(frame, WM_CLOSE, 0, 0);
    }
    wait_for(|| app.0.try_wait().unwrap());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn restores_background_sites_without_creating_webview() {
    use gg_browser::chrome::{ACTION, RESTORE_SESSION, options::DIAL_BASE};
    let dir = std::env::temp_dir().join(format!("gg-comfort-{}", std::process::id()));
    let profile = dir.join("GG Browser");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(profile.join("Dial")).unwrap();
    std::fs::write(profile.join("restore-web"), "1").unwrap();
    std::fs::write(
        profile.join("web-session.json"),
        r#"[1,[["https://example.org/","Saved site"],["",""]]]"#,
    )
    .unwrap();
    for i in 0..7 {
        std::fs::write(
            profile.join(format!("Dial/{i}.json")),
            format!(r#"{{"name":"Site {i}","url":"https://example.org/{i}"}}"#),
        )
        .unwrap();
    }
    // One red pixel in an uncompressed 24-bit BMP with a four-byte scanline.
    let mut bmp = vec![0u8; 58];
    bmp[..2].copy_from_slice(b"BM");
    for (offset, n) in [(2, 58u32), (10, 54), (14, 40), (18, 1), (22, 1)] {
        bmp[offset..offset + 4].copy_from_slice(&n.to_le_bytes());
    }
    bmp[26] = 1;
    bmp[28] = 24;
    bmp[56] = 255;
    let photo = dir.join("фон.bmp");
    std::fs::write(&photo, bmp).unwrap();
    let wallpaper = profile.join("dial-background.json");
    std::fs::write(&wallpaper, serde_json::to_vec(&photo).unwrap()).unwrap();
    let mut app = App(Command::new(browser_exe())
        .arg("--web")
        .env("LOCALAPPDATA", &dir)
        .spawn()
        .unwrap());
    unsafe {
        let frame = wait_for(|| find_window(w!("GGWebWindow"), Some(app.0.id()), "Новая вкладка"));
        wait_for(|| (text(GetDlgItem(frame, 256)) == "Saved site").then_some(()));
        wait_for(|| (IsWindowVisible(GetDlgItem(frame, 258)) != 0).then_some(()));
        for (slot, expected) in [
            (0, "Яндекс"),
            (1, "Google"),
            (2, "YouTube"),
            (3, "Steam"),
            (4, "Google Диск"),
            (5, "Site 0"),
            (9, "Site 4"),
            (11, "Site 6"),
        ] {
            wait_for(|| {
                let hwnd = GetDlgItem(frame, (DIAL_BASE + slot) as i32);
                (IsWindowVisible(hwnd) != 0 && text(hwnd) == expected).then_some(())
            });
        }
        wait_for(|| (!GetPropW(frame, w!("GG.DialWallpaper")).is_null()).then_some(()));
        PostMessageW(frame, ACTION, gg_browser::chrome::options::OPTIONS, 0);
        let page = wait_for(|| {
            let page = FindWindowExW(frame, null_mut(), w!("GGBrowserSettings"), null());
            (IsWindowVisible(page) != 0).then_some(page)
        });
        let theme = GetDlgItem(page, 115);
        assert_eq!(SendMessageW(theme, CB_GETCOUNT, 0, 0), 3);
        for (selection, saved) in [(1, "light"), (2, "dark"), (0, "pirate")] {
            SendMessageW(theme, CB_SETCURSEL, selection, 0);
            SendMessageW(
                page,
                WM_COMMAND,
                115 | ((CBN_SELCHANGE as usize) << 16),
                theme as LPARAM,
            );
            wait_for(|| {
                std::fs::read_to_string(profile.join("appearance"))
                    .ok()
                    .filter(|value| value == &format!("{saved} 13\n"))
            });
        }
        SendMessageW(GetDlgItem(page, 117), BM_CLICK, 0, 0);
        wait_for(|| (!wallpaper.exists()).then_some(()));
        SendMessageW(GetDlgItem(frame, 261), BM_CLICK, 0, 0);
        wait_for(|| (IsWindowVisible(page) == 0).then_some(()));
        assert!(GetPropW(frame, w!("GG.DialWallpaper")).is_null());
        SetWindowPos(frame, null_mut(), 0, 0, 550, 320, SWP_NOMOVE | SWP_NOZORDER);
        let bar = GetDlgItem(frame, 95);
        wait_for(|| (IsWindowVisible(bar) != 0).then_some(()));
        SendMessageW(frame, WM_VSCROLL, SB_BOTTOM as usize, bar as isize);
        wait_for(|| (text(GetDlgItem(frame, DIAL_BASE as i32)) == "Добавить сайт").then_some(()));
        SendMessageW(frame, WM_VSCROLL, SB_LINEUP as usize, bar as isize);
        wait_for(|| {
            (0..4)
                .any(|i| text(GetDlgItem(frame, (DIAL_BASE + i) as i32)) == "Site 6")
                .then_some(())
        });
        assert!(!profile.join("WebView2").exists());
        PostMessageW(frame, ACTION, RESTORE_SESSION, 0);
        wait_for(|| (!profile.join("restore-web").exists()).then_some(()));
        PostMessageW(frame, WM_CLOSE, 0, 0);
    }
    wait_for(|| app.0.try_wait().unwrap());
    assert!(!profile.join("web-session.json").exists());
    std::fs::remove_dir_all(dir).unwrap();
}
