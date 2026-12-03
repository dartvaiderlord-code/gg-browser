#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod web;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use gg_browser::chrome::{Mode, message};
    let mut args = std::env::args().skip(1);
    let first = args.next();
    let (mode, url) = match first.as_deref() {
        Some("--reader") => (Mode::Reader, args.next()),
        Some("--web") => (Mode::Web, args.next()),
        _ => (Mode::preferred(), first),
    };
    let result = if mode == Mode::Web {
        unsafe { web::run(url) }
    } else {
        mode.launch(url.as_deref()).map_err(|e| {
            format!("Не удалось открыть режим чтения. Распакуйте оба EXE в одну папку.\n{e}")
        })
    };
    if let Err(e) = result {
        message(&e);
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

// The portable entry point also exercises exactly the fetch-and-parse pipeline used by Windows.
#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    if gg_browser::javascript::worker_requested() {
        return gg_browser::javascript::worker_main();
    }
    use gg_browser::{address, network};
    let Some(input) = std::env::args().nth(1) else {
        eprintln!("Использование: gg-browser <URL>");
        return std::process::ExitCode::FAILURE;
    };
    match address(&input).and_then(|url| network::fetch(&network::agent(), url)) {
        Ok(page) => {
            println!("{}", page.document.text);
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}
