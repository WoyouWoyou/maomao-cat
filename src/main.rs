#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod notify;

#[cfg(target_os = "macos")]
fn main() {
    if let Err(error) = run() {
        eprintln!("maomao-cat: {error}");
        std::process::exit(1);
    }
}

#[cfg(target_os = "macos")]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None => macos::run(false)?,
        Some("--smoke") => macos::run(true)?,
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

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("maomao-cat currently requires macOS.");
    std::process::exit(1);
}
