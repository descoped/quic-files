//! The command the release workflow runs: what it must refuse.

use std::{fs, path::Path, process::Command};

/// Runs `quicfiles-update` with `private` as the key, and gives whether it went well and what it said.
fn run(args: &[&str], private: Option<&str>) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_quicfiles-update"));
    command.args(args).env_remove("SPARKLE_PRIVATE_KEY");
    if let Some(private) = private {
        command.env("SPARKLE_PRIVATE_KEY", private);
    }
    let out = command.output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    (out.status.success(), said)
}

#[test]
fn signs_nothing_that_installed_copies_would_refuse() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
    let package = path("QuicFiles-0.4.0-full.nupkg");
    let signature = path("QuicFiles-0.4.0-full.nupkg.sig");
    fs::write(&package, "the new version").unwrap();
    let refused = |args: &[&str], private: Option<&str>, why: &str| {
        let (ok, said) = run(args, private);
        assert!(!ok && said.contains(why), "{said}");
        // The key is never said.
        assert!(private.is_none_or(|key| !said.contains(key)), "{said}");
        assert!(!Path::new(&signature).exists());
    };
    // A key of the test's own, not the one the app carries.
    let other_key = Some("AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=");
    let sign = ["sign", &package, "0.4.0"];
    refused(&sign, other_key, "not the one whose public half");
    refused(&sign, None, "SPARKLE_PRIVATE_KEY is not set");
    refused(&["sign", &package, "0.5.0"], other_key, "is named");
    refused(&["check", &package, "0.4.0"], None, "cannot read");
    refused(&["sing", &package, "0.4.0"], None, "sign or check");
    refused(&["sign"], None, "usage");

    // A signature that is not the update key's.
    fs::write(&signature, include_str!("openssl.sig")).unwrap();
    let (ok, said) = run(&["check", &package, "0.4.0"], None);
    assert!(
        !ok && said.contains("not signed by QuicFiles' makers"),
        "{said}"
    );
}
