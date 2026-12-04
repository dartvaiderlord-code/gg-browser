#![cfg(windows)]
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    os::windows::io::AsRawHandle,
    process::{Child, Command},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM},
        System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        UI::{
            Input::KeyboardAndMouse::{VK_RETURN, VK_TAB},
            WindowsAndMessaging::*,
        },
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

unsafe fn assert_tab_controls(window: HWND) {
    use windows_sys::Win32::Foundation::RECT;
    unsafe {
        let mut close = RECT::default();
        let mut add = RECT::default();
        assert_ne!(GetWindowRect(GetDlgItem(window, 17), &mut close), 0);
        assert_ne!(GetWindowRect(GetDlgItem(window, 16), &mut add), 0);
        assert!(
            close.right <= add.left,
            "close tab must be to the left of new tab"
        );
    }
}

fn memory(child: &Child) -> usize {
    let mut info = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    assert_ne!(
        unsafe { GetProcessMemoryInfo(child.as_raw_handle(), &mut info, size) },
        0
    );
    info.WorkingSetSize
}

#[test]
fn desktop_navigation() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let location = format!("http://{}/first", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        for expected in ["/first", "/second", "/first", "/search?q=rust+tabs"] {
            let (mut socket, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(&socket).lines().map(Result::unwrap);
            assert_eq!(
                lines.next().unwrap().split_whitespace().nth(1),
                Some(expected)
            );
            for line in lines {
                if line.is_empty() {
                    break;
                }
            }
            let html = format!(
                "<title>{expected}</title><h1>Article</h1><p>Read <a href='/second'>next</a></p><span id='js'>Pending</span><button onclick=\"document.getElementById('js').textContent='Clicked'\">Count</button><script>setTimeout(()=>document.getElementById('js').textContent='Timer ran', 60)</script><form action='/search'><input name='q' type='search'></form>"
            );
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len()).unwrap();
        }
    });
    let exe = std::env::current_exe().unwrap();
    let exe = exe
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("gg-reader.exe");
    let mut app = App(Command::new(exe)
        .env("NO_PROXY", "127.0.0.1")
        .env("no_proxy", "127.0.0.1")
        .spawn()
        .unwrap());
    unsafe {
        let window = wait_for(|| {
            let mut previous = null_mut();
            loop {
                let hwnd = FindWindowExW(null_mut(), previous, w!("GGReaderWindow"), null());
                if hwnd.is_null() {
                    return None;
                }
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, &mut pid);
                if pid == app.0.id() && text(hwnd).contains("Начальная страница") {
                    return Some(hwnd);
                }
                previous = hwnd;
            }
        });
        assert_tab_controls(window);
        let home_bytes = memory(&app.0);
        let edit = GetDlgItem(window, 7);
        let page = GetDlgItem(window, 8);
        let url: Vec<u16> = location.encode_utf16().chain([0]).collect();
        SendMessageW(edit, WM_SETTEXT, 0, url.as_ptr() as LPARAM);
        SendMessageW(GetDlgItem(window, 5), BM_CLICK, 0, 0);
        wait_for(|| text(window).starts_with("/first").then_some(()));
        assert!(text(page).contains("Read next"));
        wait_for(|| text(page).contains("Timer ran").then_some(()));
        PostMessageW(page, WM_KEYDOWN, VK_TAB as usize, 0);
        PostMessageW(page, WM_KEYDOWN, VK_TAB as usize, 0);
        PostMessageW(page, WM_KEYDOWN, VK_RETURN as usize, 0);
        wait_for(|| text(page).contains("Clicked").then_some(()));
        eprintln!(
            "Process working set: home {} KiB, article {} KiB",
            home_bytes / 1024,
            memory(&app.0) / 1024
        );
        PostMessageW(page, WM_KEYDOWN, VK_TAB as usize, 0);
        PostMessageW(page, WM_KEYDOWN, VK_RETURN as usize, 0);
        wait_for(|| text(window).starts_with("/second").then_some(()));
        SendMessageW(GetDlgItem(window, 2), BM_CLICK, 0, 0);
        wait_for(|| text(window).starts_with("/first").then_some(()));
        assert_eq!(text(edit), location);
        let query = GetDlgItem(window, 20);
        assert_ne!(IsWindowVisible(query), 0);
        SendMessageW(page, windows_sys::Win32::UI::Controls::EM_SETSEL, 0, 7);
        SendMessageW(page, WM_COPY, 0, 0);
        SendMessageW(query, WM_PASTE, 0, 0);
        assert_eq!(text(query), "Article");
        SendMessageW(query, WM_SETTEXT, 0, w!("rust tabs") as LPARAM);
        SendMessageW(GetDlgItem(window, 16), BM_CLICK, 0, 0);
        wait_for(|| text(window).starts_with("Начальная страница").then_some(()));
        assert_eq!(IsWindowVisible(query), 0);
        SendMessageW(GetDlgItem(window, 17), BM_CLICK, 0, 0);
        wait_for(|| text(window).starts_with("/first").then_some(()));
        assert_eq!(text(query), "rust tabs");
        SendMessageW(GetDlgItem(window, 18), BM_CLICK, 0, 0);
        wait_for(|| {
            text(window)
                .starts_with("/search?q=rust+tabs")
                .then_some(())
        });
        PostMessageW(window, WM_CLOSE, 0, 0);
    }
    wait_for(|| app.0.try_wait().unwrap());
    server.join().unwrap();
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
fn web_home_is_lazy_and_remembers_reader() {
    let dir = std::env::temp_dir().join(format!("gg-startup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut web = App(Command::new(browser_exe())
        .env("LOCALAPPDATA", &dir)
        .spawn()
        .unwrap());
    unsafe {
        let frame = wait_for(|| find_window(w!("GGWebWindow"), Some(web.0.id()), "Новая вкладка"));
        assert_tab_controls(frame);
        assert!(
            GetDlgItem(frame, 20).is_null(),
            "web home uses the main address field"
        );
        SendMessageW(GetDlgItem(frame, 16), BM_CLICK, 0, 0);
        wait_for(|| {
            (SendMessageW(
                GetDlgItem(frame, 19),
                windows_sys::Win32::UI::Controls::TCM_GETITEMCOUNT,
                0,
                0,
            ) == 2)
                .then_some(())
        });
        assert!(!dir.join("GG Browser/WebView2").exists());
        PostMessageW(
            frame,
            gg_browser::chrome::ACTION,
            gg_browser::chrome::READER_MODE,
            0,
        );
        let reader = wait_for(|| reader_child(web.0.id()));
        wait_for(|| {
            (std::fs::read_to_string(dir.join("GG Browser/mode"))
                .ok()
                .as_deref()
                == Some("reader"))
            .then_some(())
        });
        PostMessageW(reader, WM_CLOSE, 0, 0);
        PostMessageW(frame, WM_CLOSE, 0, 0);
        wait_for(|| web.0.try_wait().unwrap());
        wait_for(|| (IsWindow(reader) == 0).then_some(()));
        let mut launcher = App(Command::new(browser_exe())
            .env("LOCALAPPDATA", &dir)
            .spawn()
            .unwrap());
        let reader = wait_for(|| reader_child(launcher.0.id()));
        assert!(wait_for(|| launcher.0.try_wait().unwrap()).success());
        assert!(!dir.join("GG Browser/WebView2").exists());
        PostMessageW(reader, WM_CLOSE, 0, 0);
    }
    let _ = std::fs::remove_dir_all(dir);
}

unsafe fn reader_child(parent: u32) -> Option<HWND> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::*,
    };
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        let mut ok = Process32FirstW(snapshot, &mut entry);
        while ok != 0 {
            if entry.th32ParentProcessID == parent {
                found = find_window(
                    w!("GGReaderWindow"),
                    Some(entry.th32ProcessID),
                    "Начальная страница",
                );
                if found.is_some() {
                    break;
                }
            }
            ok = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
        found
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
    let received_pages = pages.clone();
    let observed = requests.clone();
    thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            let observed = observed.clone();
            let received_pages = received_pages.clone();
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
        let dialog =
            wait_for(|| find_window(w!("GGBrowserSettings"), Some(app.0.id()), "Настройки"));
        SendMessageW(GetDlgItem(dialog, 104), BM_CLICK, 0, 0);
        SendMessageW(GetDlgItem(dialog, IDOK), BM_CLICK, 0, 0);
        SendMessageW(GetDlgItem(frame, 4), BM_CLICK, 0, 0);
        wait_title("Ad allowed");
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        SendMessageW(GetDlgItem(frame, 16), BM_CLICK, 0, 0);
        wait_for(|| text(frame).contains("Новая вкладка").then_some(()));
        SendMessageW(GetDlgItem(frame, 17), BM_CLICK, 0, 0);
        wait_for(|| text(frame).contains("Ad allowed").then_some(()));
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
        SendMessageW(GetDlgItem(frame, 17), BM_CLICK, 0, 0);
        wait_for(|| text(frame).contains("Новая вкладка").then_some(()));
        PostMessageW(frame, ACTION, REOPEN, 0);
        wait_title("Ad allowed");
        PostMessageW(frame, WM_CLOSE, 0, 0);
    }
    wait_for(|| app.0.try_wait().unwrap());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn settings_shortcuts_reader_links_and_restart() {
    use gg_browser::{
        chrome::options,
        settings::{Home, Search, Settings},
    };
    use std::fs;
    use windows_sys::Win32::UI::{Controls::TCM_GETITEMCOUNT, HiDpi::GetDpiForWindow};
    let dir = std::env::temp_dir().join(format!("gg-browser-settings-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut socket) = conn else {
                break;
            };
            let mut reader = BufReader::new(&socket);
            let mut first = String::new();
            if reader.read_line(&mut first).unwrap_or(0) == 0 {
                continue;
            }
            for line in reader.lines() {
                if line.unwrap_or_default().is_empty() {
                    break;
                }
            }
            let html = if first.starts_with("GET /next ") {
                "<title>Second fixture</title><p>Second</p>"
            } else {
                "<title>Shortcut fixture</title><p><a href='/next'>Follow this link</a></p>"
            };
            let _ = write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                html.len()
            );
        }
    });
    let launch = || {
        App(Command::new(browser_exe().with_file_name("gg-reader.exe"))
            .env("LOCALAPPDATA", &dir)
            .env("no_proxy", "127.0.0.1")
            .spawn()
            .unwrap())
    };
    let mut app = launch();
    unsafe {
        let frame = wait_for(|| find_window(w!("GGReaderWindow"), Some(app.0.id()), "Начальная"));
        let settings = || {
            PostMessageW(frame, gg_browser::chrome::ACTION, options::OPTIONS, 0);
            wait_for(|| find_window(w!("GGBrowserSettings"), Some(app.0.id()), "Настройки"))
        };
        let dialog = settings();
        let set = |h, text: &str| {
            let v: Vec<u16> = text.encode_utf16().chain([0]).collect();
            SendMessageW(h, WM_SETTEXT, 0, v.as_ptr() as isize);
        };
        set(GetDlgItem(dialog, 110), "Local site");
        set(GetDlgItem(dialog, 111), &url);
        SendMessageW(GetDlgItem(dialog, 103), CB_SETCURSEL, 2, 0);
        SendMessageW(GetDlgItem(dialog, 104), BM_CLICK, 0, 0);
        SendMessageW(GetDlgItem(dialog, 105), BM_CLICK, 0, 0);
        SendMessageW(GetDlgItem(dialog, IDOK), BM_CLICK, 0, 0);
        let tile = GetDlgItem(frame, options::DIAL_BASE as i32);
        wait_for(|| (text(tile) == "Local site" && IsWindowVisible(tile) != 0).then_some(()));
        let path = dir.join("GG Browser/browser.json");
        let cfg = Settings::read(&path);
        assert!(cfg.search == Search::DuckDuckGo && !cfg.block_ads && !cfg.animations);
        SendMessageW(tile, BM_CLICK, 0, 0);
        wait_for(|| text(frame).contains("Shortcut fixture").then_some(()));
        let page = GetDlgItem(frame, 8);
        let mut r = Default::default();
        GetClientRect(page, &mut r);
        let scale = GetDpiForWindow(page) as i32;
        let x = ((r.right - 790 * scale / 96) / 2).max(24 * scale / 96) + 35 * scale / 96;
        let y = 37 * scale / 96;
        let pos = (x | (y << 16)) as isize;
        SendMessageW(page, WM_MBUTTONDOWN, 0, pos);
        SendMessageW(page, WM_MBUTTONUP, 0, pos);
        wait_for(|| {
            (SendMessageW(GetDlgItem(frame, 19), TCM_GETITEMCOUNT, 0, 0) == 2).then_some(())
        });
        SendMessageW(page, WM_LBUTTONDOWN, 1, pos);
        SendMessageW(page, WM_LBUTTONUP, 0, pos);
        wait_for(|| text(frame).contains("Second fixture").then_some(()));
        let dialog = settings();
        SendMessageW(GetDlgItem(dialog, 101), CB_SETCURSEL, 2, 0);
        set(GetDlgItem(dialog, 102), &url);
        SendMessageW(GetDlgItem(dialog, IDOK), BM_CLICK, 0, 0);
        wait_for(|| (Settings::read(&path).home == Home::Site).then_some(()));
        PostMessageW(frame, WM_CLOSE, 0, 0);
        wait_for(|| app.0.try_wait().unwrap());
        let mut next = launch();
        let frame =
            wait_for(|| find_window(w!("GGReaderWindow"), Some(next.0.id()), "Shortcut fixture"));
        PostMessageW(frame, WM_CLOSE, 0, 0);
        wait_for(|| next.0.try_wait().unwrap());
    }
    let _ = fs::remove_dir_all(dir);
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
        assert_eq!(
            SendMessageW(
                GetDlgItem(frame, 19),
                windows_sys::Win32::UI::Controls::TCM_GETITEMCOUNT,
                0,
                0
            ),
            2
        );
        for (slot, expected) in [
            (0, "Википедия"),
            (4, "Site 0"),
            (8, "Site 4"),
            (10, "Site 6"),
        ] {
            wait_for(|| {
                let hwnd = GetDlgItem(frame, (DIAL_BASE + slot) as i32);
                (IsWindowVisible(hwnd) != 0 && text(hwnd) == expected).then_some(())
            });
        }
        wait_for(|| (!GetPropW(frame, w!("GG.DialWallpaper")).is_null()).then_some(()));
        PostMessageW(frame, ACTION, gg_browser::chrome::CLEAR_WALLPAPER, 0);
        wait_for(|| {
            (!wallpaper.exists() && GetPropW(frame, w!("GG.DialWallpaper")).is_null()).then_some(())
        });
        SetWindowPos(frame, null_mut(), 0, 0, 550, 320, SWP_NOMOVE | SWP_NOZORDER);
        let bar = GetDlgItem(frame, 95);
        wait_for(|| (IsWindowVisible(bar) != 0).then_some(()));
        SendMessageW(frame, WM_VSCROLL, SB_BOTTOM as usize, bar as isize);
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
