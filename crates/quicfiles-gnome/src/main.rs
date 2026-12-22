//! QuicFiles for Linux, a GNOME app in GTK 4 and libadwaita. The window talks to `quicfilesd`, the service
//! beside it that does the sharing, the same one the Mac app, the Windows app and the command line use: it
//! starts it when it is not running, follows its events and puts the owner's answers to it.
//!
//! GTK runs on the main thread; the service is talked to from a Tokio runtime, and what it says is handed
//! to the main loop and drawn there.

// The lists and rows are plain Rust, tested on any system; only Linux draws them.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod activity;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod folder;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod format;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod history;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod state;

#[cfg(target_os = "linux")]
mod gnome;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    gnome::run()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!(
        "quicfiles-gnome is QuicFiles for Linux (GNOME). On this system, use the QuicFiles app made for it."
    );
    std::process::ExitCode::FAILURE
}
