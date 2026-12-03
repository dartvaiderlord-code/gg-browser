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
        .join("gg-browser.exe");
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
