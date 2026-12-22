//! `quicfiles send` as a program, against a stand-in for the service that ends the share when it is told to.
#![cfg(unix)]

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use quicfiles_core::{
    api::{EndReason, Event, ShareInfo},
    control::ControlInfo,
};

#[derive(Clone, Copy, PartialEq)]
enum Service {
    /// The share ends before the answer that it was made.
    EndsAtOnce,
    /// The share has just ended by itself when it is asked to stop it.
    EndedBeforeTheStop,
    /// It takes the stop, and never says that the share ended.
    NeverStops,
    /// It cannot give the event stream.
    NoEvents,
}

fn share() -> ShareInfo {
    ShareInfo {
        id: "ab12cd34".into(),
        name: "a.bin".into(),
        path: "/tmp/a.bin".into(),
        len: 4,
        zipped_files: None,
        sha256: "0".repeat(64),
        link: "http://127.0.0.1:9/tok".into(),
        created_at: 0,
        expires_at: u64::MAX,
        max_downloads: 1,
        completed: 0,
        allow: Vec::new(),
        passphrase: false,
        active_downloads: 0,
        sealed: false,
        curl: None,
        curl_windows: None,
        pending: false,
    }
}

/// Who listens to the events now; what is sent before they listen, they miss.
type Listener = Arc<Mutex<Option<TcpStream>>>;

fn tell(listener: &Listener, event: &Event) {
    if let Some(conn) = &mut *listener.lock().unwrap() {
        let _ = write!(conn, "data: {}\n\n", serde_json::to_string(event).unwrap());
    }
}

/// Answers one request, and gives its method and path.
fn answer(mut conn: TcpStream, service: Service, listener: &Listener) -> String {
    let mut reader = BufReader::new(conn.try_clone().unwrap());
    let mut line = || {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        line.trim_end().to_lowercase()
    };
    let asked = line().trim_end_matches(" http/1.1").to_owned();
    let mut len = 0;
    loop {
        let header = line();
        if header.is_empty() {
            break;
        }
        if let Some(n) = header.strip_prefix("content-length:") {
            len = n.trim().parse().unwrap();
        }
    }
    // Read whole, or closing the connection would reset it.
    reader.read_exact(&mut vec![0; len]).unwrap();
    let ended = Event::ShareEnded {
        id: share().id,
        reason: EndReason::LimitReached,
    };
    let (status, body) = match asked.as_str() {
        "get /v1/health" => (
            "200 OK",
            format!(r#"{{"version":"{}","pid":1}}"#, env!("CARGO_PKG_VERSION")),
        ),
        "get /v1/shares" => ("200 OK", "[]".into()),
        "get /v1/events" if service != Service::NoEvents => {
            conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")
                .unwrap();
            *listener.lock().unwrap() = Some(conn);
            // Shown once `send` follows the share, so the tests know when it does.
            tell(
                listener,
                &Event::DownloadStarted {
                    id: share().id,
                    from: "203.0.113.7".into(),
                    resumed_at_percent: None,
                },
            );
            return asked;
        }
        "post /v1/shares" => {
            if service == Service::EndsAtOnce {
                tell(listener, &ended);
            }
            ("201 Created", serde_json::to_string(&share()).unwrap())
        }
        "delete /v1/shares/ab12cd34" if service == Service::EndedBeforeTheStop => {
            tell(listener, &ended);
            ("404 Not Found", r#"{"error":"no such share"}"#.into())
        }
        "delete /v1/shares/ab12cd34" => ("204 No Content", String::new()),
        _ => ("500 Internal Server Error", r#"{"error":"no"}"#.into()),
    };
    write!(
        conn,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    asked
}

struct Sending {
    child: Child,
    asked: Arc<Mutex<Vec<String>>>,
    home: PathBuf,
}

/// Runs `quicfiles send` on a file, with `args`, against a service of this kind.
fn send(service: Service, args: &[&str]) -> Sending {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let home = std::env::temp_dir().join(format!(
        "quicfiles-send-test-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&home).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let control = ControlInfo {
        port: listener.local_addr().unwrap().port(),
        token: "key".into(),
        pid: 1,
    };
    std::fs::write(
        home.join("control.json"),
        serde_json::to_string(&control).unwrap(),
    )
    .unwrap();
    let file = home.join("a.bin");
    std::fs::write(&file, "data").unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    std::thread::spawn(move || {
        let events = Listener::default();
        for conn in listener.incoming() {
            let request = answer(conn.unwrap(), service, &events);
            seen.lock().unwrap().push(request);
        }
    });
    let child = Command::new(env!("CARGO_BIN_EXE_quicfiles"))
        .args(["send", "--local", "--no-copy"])
        .args(args)
        .arg(&file)
        .env("QUICFILES_HOME", &home)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    Sending { child, asked, home }
}

impl Drop for Sending {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

impl Sending {
    fn waits_until_followed(&mut self) {
        let mut out = BufReader::new(self.child.stdout.take().unwrap()).lines();
        assert!(
            out.any(|l| l.unwrap().contains("Download started")),
            "it ended"
        );
        // Read on, or its next line finds the pipe closed.
        std::thread::spawn(move || out.for_each(drop));
        std::thread::sleep(Duration::from_millis(200));
    }

    fn press_ctrl_c(&self) {
        let sent = Command::new("kill")
            .args(["-INT", &self.child.id().to_string()])
            .status();
        assert!(sent.unwrap().success());
    }

    fn asked(&self, request: &str) -> bool {
        self.asked.lock().unwrap().iter().any(|r| r == request)
    }

    /// How it exits, or None when it still runs after 10 seconds.
    fn exit(&mut self) -> Option<ExitStatus> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if let Some(status) = self.child.try_wait().unwrap() {
                return Some(status);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        None
    }
}

/// A share can end before `send` has its answer, stopped in an app or downloaded at once.
#[test]
fn a_share_that_ends_at_once_is_seen_to_end() {
    let mut sending = send(Service::EndsAtOnce, &[]);
    let status = sending.exit().expect("it waits for an end it has missed");
    assert!(status.success(), "{status}");
}

/// Left in the background, the share is not followed: the link is shown whatever the event stream does.
#[test]
fn a_detached_share_needs_no_events() {
    let mut sending = send(Service::NoEvents, &["--detach"]);
    assert!(sending.exit().expect("it returns at once").success());
    assert!(!sending.asked("get /v1/events"));
}

#[test]
fn ctrl_c_on_a_share_that_just_ended_is_no_error() {
    let mut sending = send(Service::EndedBeforeTheStop, &[]);
    sending.waits_until_followed();
    sending.press_ctrl_c();
    let status = sending.exit().expect("it does not end");
    assert!(sending.asked("delete /v1/shares/ab12cd34"));
    assert!(status.success(), "{status}");
}

#[test]
fn a_second_ctrl_c_ends_it_at_once() {
    let mut sending = send(Service::NeverStops, &[]);
    sending.waits_until_followed();
    sending.press_ctrl_c();
    std::thread::sleep(Duration::from_millis(500));
    assert!(sending.asked("delete /v1/shares/ab12cd34"));
    assert!(sending.child.try_wait().unwrap().is_none());
    sending.press_ctrl_c();
    let status = sending.exit().expect("the second Ctrl-C does nothing");
    assert_eq!(status.code(), Some(130));
}
