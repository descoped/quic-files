//! The file that says how to reach the daemon, and holds the key that controls it. A test binary of its
//! own: it sets `QUICFILES_HOME`, which no other test may see change while it runs.

use quicfiles_core::control::{self, ControlInfo};

#[test]
fn the_control_file_is_the_owners_alone_and_whole() {
    let parent = tempfile::tempdir().unwrap();
    let home = parent.path().join("new").join("quicfiles");
    // SAFETY: the only test in this binary, so no other thread reads the environment meanwhile.
    unsafe { std::env::set_var("QUICFILES_HOME", &home) };

    let first = ControlInfo {
        port: 4100,
        token: "a".repeat(64),
        pid: 1,
    };
    control::write(&first).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&home), 0o700, "the folder");
        assert_eq!(mode(&home.join("control.json")), 0o600, "the file");
    }
    let names: Vec<_> = std::fs::read_dir(&home)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        names,
        ["control.json"],
        "nothing half written is left beside it"
    );

    // A daemon that starts later takes the file over; the one before, stopping, leaves it alone.
    let second = ControlInfo {
        port: 4200,
        token: "b".repeat(64),
        pid: 2,
    };
    control::write(&second).unwrap();
    control::remove_if_owned(first.pid);
    let read = control::read().unwrap().expect("still there");
    assert_eq!(
        (read.port, read.token.as_str(), read.pid),
        (4200, second.token.as_str(), 2)
    );
    control::remove_if_owned(second.pid);
    assert!(control::read().unwrap().is_none());

    // A damaged file is an error that names it, not a daemon that seems not to run.
    std::fs::write(home.join("control.json"), "{\"port\":").unwrap();
    let err = format!("{:#}", control::read().unwrap_err());
    assert!(err.contains("control.json"), "{err}");
}
