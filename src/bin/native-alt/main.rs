// Diagnostic only; unavailable to a normal default build.
#![cfg_attr(windows, windows_subsystem = "windows")]
mod contract;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    if let Err(error) = win::run() {
        // No sensitive values or paths are logged or persisted.
        eprintln!("{error}");
        std::process::exit(2);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Native UI diagnostic requires Windows 11.");
    std::process::exit(2);
}
