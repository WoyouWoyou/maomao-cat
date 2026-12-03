#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod notify;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod pose;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod skin;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(target_os = "windows")]
use windows as platform;

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn main() {
    #[cfg(target_os = "windows")]
    if std::env::args_os().nth(1).is_some() {
        windows::attach_cli_console();
    }
    if let Err(error) = run() {
        eprintln!("maomao-cat: {error}");
        std::process::exit(1);
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None => platform::run(false)?,
        Some("--smoke") => platform::run(true)?,
        Some("notify") => {
            let title = args
                .next()
                .ok_or("usage: maomao-cat notify TITLE [MESSAGE]")?;
            let message = args.next().unwrap_or_default();
            if args.next().is_some() {
                return Err("wrap the title and message in separate quoted arguments".into());
            }
            notify::send(notify::Notice { title, message })?;
        }
        Some("socket-path") => println!("{}", notify::socket_path()?.display()),
        Some("--help" | "-h") => println!(
            "maomao-cat\n\nUsage:\n  maomao-cat [--smoke]\n  maomao-cat notify TITLE [MESSAGE]\n  maomao-cat socket-path"
        ),
        Some(_) => return Err("unknown command; see --help".into()),
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn main() {
    eprintln!("maomao-cat requires macOS or Windows.");
    std::process::exit(1);
}
