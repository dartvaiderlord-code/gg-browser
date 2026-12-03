#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
#[path = "../desktop/mod.rs"]
mod desktop;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    if gg_browser::javascript::worker_requested() {
        return gg_browser::javascript::worker_main();
    }
    desktop::run(std::env::args().nth(1));
    std::process::ExitCode::SUCCESS
}
#[cfg(not(windows))]
fn main() {
    eprintln!("Для чтения на Linux запустите gg-browser <URL>.");
}
