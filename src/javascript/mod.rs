//! A Boa realm lives in a disposable process, with bounded memory, IPC and wall time.
mod dom;
mod engine;
mod fetch;
mod jobs;
mod modules;

use crate::{document::Document, network::Source};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, ExitCode, Stdio},
    sync::mpsc,
    time::Duration,
};
use url::Url;

const FLAG: &str = "--gg-script-worker";
const MESSAGE_LIMIT: usize = 32 * 1024 * 1024;
const REPLY_TIMEOUT: Duration = Duration::from_secs(8);

pub(crate) fn javascript_mime(mime: &str) -> bool {
    matches!(
        mime.trim().to_ascii_lowercase().as_str(),
        "text/javascript"
            | "application/javascript"
            | "text/ecmascript"
            | "application/ecmascript"
            | "application/x-javascript"
    )
}

#[derive(Serialize, Deserialize)]
enum Request {
    Open { url: String, html: String },
    Click(usize),
    Tick,
}

#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    html: String,
    pub executed: usize,
    errors: usize,
    pub live: bool,
    pub changed: bool,
    next_ms: Option<u64>,
    pub follow: bool,
    notice: Option<String>,
}
impl Snapshot {
    pub fn status(&self) -> String {
        if let Some(msg) = &self.notice {
            return msg.clone();
        }
        if self.executed == 0 && self.errors == 0 {
            return String::new();
        }
        format!("JS · выполнено {} · ошибок {}", self.executed, self.errors)
    }
    pub fn document(&self, location: &Url) -> Document {
        crate::document::scripted_html(&self.html, location)
    }
}

fn read_message(reader: &mut impl BufRead) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut line = Vec::new();
    reader
        .take(MESSAGE_LIMIT as u64 + 1)
        .read_until(b'\n', &mut line)
        .map_err(|e| e.to_string())?;
    if line.len() > MESSAGE_LIMIT || line.last() != Some(&b'\n') {
        return Err("процесс скриптов завершился или превысил лимит".into());
    }
    Ok(line)
}

pub struct Session {
    child: Child,
    pub next_ms: Option<u64>,
    commands: mpsc::Sender<Vec<u8>>,
    replies: mpsc::Receiver<Result<Snapshot, String>>,
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Session {
    pub fn start(source: &Source) -> Result<(Option<Self>, Snapshot), String> {
        let mut child = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
            .arg(FLAG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let (commands, rx) = mpsc::channel::<Vec<u8>>();
        let (tx, replies) = mpsc::channel();
        std::thread::spawn(move || {
            for message in rx {
                let result = (|| {
                    input
                        .write_all(&message)
                        .and_then(|_| input.write_all(b"\n"))
                        .and_then(|_| input.flush())
                        .map_err(|e| e.to_string())?;
                    serde_json::from_slice::<Result<Snapshot, String>>(&read_message(&mut output)?)
                        .map_err(|e| e.to_string())?
                })();
                let failed = result.is_err();
                if tx.send(result).is_err() || failed {
                    break;
                }
            }
        });
        let mut session = Self {
            child,
            next_ms: None,
            commands,
            replies,
        };
        let snapshot = session.request(Request::Open {
            url: source.location.to_string(),
            html: source.text.clone(),
        })?;
        Ok((snapshot.live.then_some(session), snapshot))
    }
    pub fn click(&mut self, index: usize) -> Result<Snapshot, String> {
        self.request(Request::Click(index))
    }
    pub fn tick(&mut self) -> Result<Snapshot, String> {
        self.request(Request::Tick)
    }
    fn request(&mut self, req: Request) -> Result<Snapshot, String> {
        self.commands
            .send(
                serde_json::to_vec(&(
                    crate::adblock::ENABLED.load(std::sync::atomic::Ordering::Relaxed),
                    req,
                ))
                .map_err(|e| e.to_string())?,
            )
            .map_err(|_| "процесс скриптов закрыт")?;
        let snapshot = self
            .replies
            .recv_timeout(REPLY_TIMEOUT)
            .map_err(|_| "превышено время выполнения или процесс закрыт".to_string())??;
        self.next_ms = snapshot.next_ms;
        Ok(snapshot)
    }
}

pub fn worker_requested() -> bool {
    std::env::args_os().nth(1).is_some_and(|s| s == FLAG)
}
pub fn worker_main() -> ExitCode {
    if !limit_memory() {
        return ExitCode::FAILURE;
    }
    let mut input = std::io::stdin().lock();
    let mut out = std::io::stdout().lock();
    let mut page = None;
    while let Ok(message) = read_message(&mut input) {
        let command = serde_json::from_slice::<(bool, Request)>(&message).map(|(ads, command)| {
            crate::adblock::ENABLED.store(ads, std::sync::atomic::Ordering::Relaxed);
            command
        });
        let response = match command {
            Ok(Request::Open { url, html }) if page.is_none() => engine::Realm::open(url, html)
                .and_then(|mut realm| {
                    let snap = realm.snapshot(false)?;
                    page = Some(realm);
                    Ok(snap)
                }),
            Ok(Request::Tick) => page
                .as_mut()
                .ok_or_else(|| "Нет документа".to_owned())
                .and_then(engine::Realm::tick),
            Ok(Request::Click(index)) => page
                .as_mut()
                .ok_or_else(|| "Нет документа".to_owned())
                .and_then(|p| p.click(index)),
            _ => Err("Некорректная команда".to_owned()),
        };
        let done = response.as_ref().map_or(true, |s| !s.live);
        if serde_json::to_writer(&mut out, &response).is_err()
            || out.write_all(b"\n").and_then(|_| out.flush()).is_err()
        {
            break;
        }
        if done {
            break;
        }
    }
    ExitCode::SUCCESS
}

#[cfg(unix)]
fn limit_memory() -> bool {
    let n = 512 * 1024 * 1024;
    let lim = libc::rlimit {
        rlim_cur: n,
        rlim_max: n,
    };
    unsafe { libc::setrlimit(libc::RLIMIT_AS, &lim) == 0 }
}

#[cfg(windows)]
fn limit_memory() -> bool {
    use windows_sys::Win32::System::{JobObjects::*, Threading::GetCurrentProcess};
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return false;
        }
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        limits.ProcessMemoryLimit = 512 * 1024 * 1024;
        // Hold the job handle for the entire worker lifetime.
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &limits as *const _ as _,
            size_of_val(&limits) as u32,
        ) != 0
            && AssignProcessToJobObject(job, GetCurrentProcess()) != 0
    }
}
