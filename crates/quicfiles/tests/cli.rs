//! The command itself, run as a program.

use std::process::Command;

/// `status` builds the HTTP client before it finds no daemon. A missing crypto provider for rustls (which
/// iroh brings in) made it panic there, and every command that talks to the daemon with it.
#[test]
fn talks_to_the_daemon_without_panicking() {
    let home = std::env::temp_dir().join(format!("quicfiles-cli-test-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_quicfiles"))
        .arg("status")
        .env("QUICFILES_HOME", &home)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("panicked"), "{stderr}");
    let _ = std::fs::remove_dir_all(&home);
}
