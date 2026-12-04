#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod web;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    let mut args = std::env::args().skip(1);
    let input = match args.next() {
        Some(flag) if flag == "--web" => args.next(),
        input => input,
    };
    if let Err(error) = unsafe { web::run(input) } {
        gg_browser::chrome::message(&error);
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("GG Browser запускается на Windows. На этой платформе доступны тесты настроек.");
    std::process::ExitCode::FAILURE
}
