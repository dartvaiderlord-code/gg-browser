use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    process::{Child, ChildStdout, Command, Stdio},
    thread,
    time::Duration,
};

struct Worker(Child, BufReader<ChildStdout>);
impl Worker {
    fn new() -> Self {
        let exe = std::env::current_exe().unwrap();
        let name = if cfg!(windows) {
            "gg-reader.exe"
        } else {
            "gg-browser"
        };
        let mut child = Command::new(exe.parent().unwrap().parent().unwrap().join(name))
            .arg("--gg-script-worker")
            .env("no_proxy", "127.0.0.1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self(child, stdout)
    }
    fn send(&mut self, command: Value) -> Value {
        writeln!(self.0.stdin.as_mut().unwrap(), "{}", json!([true, command])).unwrap();
        let mut line = String::new();
        self.1.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).expect("worker reply");
        response.get("Ok").expect("successful snapshot").clone()
    }
    fn open(&mut self, url: &str, html: &str) -> Value {
        self.send(json!({"Open": { "url": url, "html": html }}))
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn modules_fetch_and_dom_events_share_a_realm() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/page", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming().take(4) {
            let mut socket = stream.unwrap();
            let mut reader = BufReader::new(&socket);
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let (mime, body) = match first.split_whitespace().nth(1).unwrap() {
                "/classic.js" => ("text/javascript", "globalThis.order = ['classic'];"),
                "/dir/main.js" => (
                    "text/javascript",
                    r#"
                    import {answer} from './math.js';
                    const {name} = await (await fetch('/data')).json();
                    const out = document.querySelector('#out');
                    out.textContent = [name, answer, ...order].join(' ');
                    document.querySelector('#act').addEventListener('click', event => {
                        event.preventDefault();
                        queueMicrotask(() => out.textContent = new Intl.NumberFormat('en').format(12345));
                    });
                "#,
                ),
                "/dir/math.js" => (
                    "text/javascript",
                    "class Calc { *values(){ yield 6n * 7n; } } export const [answer] = new Calc().values();",
                ),
                "/data" => ("application/json", r#"{"name":"Rust"}"#),
                other => panic!("unexpected resource {other}"),
            };
            for line in reader.lines() {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    let mut worker = Worker::new();
    let open = worker.open(
        &url,
        r#"<p id=out>loading</p><a id=act href=/else>click</a>
        <script src='/classic.js'></script><script type=module src='/dir/main.js'></script>"#,
    );
    assert_eq!(open["errors"], 0, "{open}");
    assert_eq!(open["executed"], 2);
    assert!(
        open["html"]
            .as_str()
            .unwrap()
            .contains(">Rust 42 classic</p>")
    );
    let clicked = worker.send(json!({"Click":0}));
    assert_eq!(clicked["follow"], false);
    assert!(clicked["html"].as_str().unwrap().contains(">12,345</p>"));
}

#[test]
fn pending_timers_do_not_block_load_or_outlive_cancellation() {
    let mut worker = Worker::new();
    let open = worker.open("https://example.org/", r#"<body onload="document.title='ready'">
        <p>waiting</p><script>const gone = setTimeout(()=>document.title='wrong', 5); clearTimeout(gone);
        const interval = setInterval(()=>{document.querySelector('p').textContent='done'; clearInterval(interval)},10);</script>"#);
    assert!(
        open["html"]
            .as_str()
            .unwrap()
            .contains("<title>ready</title>")
    );
    assert_eq!(open["live"], true);
    thread::sleep(Duration::from_millis(40));
    let tick = worker.send(json!("Tick"));
    assert!(tick["html"].as_str().unwrap().contains(">done</p>"));
    assert_eq!(tick["live"], false);
    assert!(tick["next_ms"].is_null());
}

#[test]
fn csp_disables_execution_and_bad_scripts_do_not_hide_later_results() {
    let html = "<p>initial</p><script>while(true){}</script><script>document.body.innerHTML='<b>completed</b>'</script>";
    let csp = Worker::new().open(
        "https://example.org/",
        &format!("<meta http-equiv='Content-Security-Policy' content=\"script-src 'none'\">{html}"),
    );
    assert_eq!(csp["executed"], 0);
    assert_eq!(csp["live"], false);
    let recovered = Worker::new().open("https://example.org/", html);
    assert_eq!(recovered["errors"], 1);
    assert_eq!(recovered["executed"], 1);
    assert!(
        recovered["html"]
            .as_str()
            .unwrap()
            .contains("<body><b>completed</b>")
    );
}

#[test]
#[cfg(not(windows))]
fn navigation_recovers_static_text_after_a_worker_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        for line in BufReader::new(&socket).lines() {
            if line.unwrap().is_empty() {
                break;
            }
        }
        let html = "<h1>Still readable</h1><script>function again(){queueMicrotask(again)} again()</script>";
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len()).unwrap();
    });
    let started = std::time::Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_gg-browser"))
        .env("no_proxy", "127.0.0.1")
        .arg(url)
        .output()
        .unwrap();
    server.join().unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "Still readable"
    );
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn inserted_script_executes_once_after_attachment() {
    let source = r#"<p id=out></p><script>
        const script = document.createElement('script');
        script.text = "document.getElementById('out').textContent += 'ran'";
        script.onload = () => document.body.appendChild(script);
        document.head.appendChild(script);
    </script>"#;
    let open = Worker::new().open("https://example.org/", source);
    assert_eq!(open["executed"], 2, "{open}");
    assert_eq!(open["errors"], 0);
    assert!(open["html"].as_str().unwrap().contains(">ran</p>"));
}
