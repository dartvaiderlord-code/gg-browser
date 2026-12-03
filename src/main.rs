#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod desktop;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    if gg_browser::javascript::worker_requested() {
        return gg_browser::javascript::worker_main();
    }
    desktop::run();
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
