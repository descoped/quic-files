//! What the tests of the window's handlers share: a thread with an event loop, and a stand-in for the service.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::{Arc, LazyLock, Mutex, mpsc},
    time::{Duration, Instant},
};

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use quicfiles_core::control::{self, ControlInfo};
use slint::{ComponentHandle, SharedString, platform::WindowEvent};

use crate::{App, AppWindow, Client, wire};

type Job = Box<dyn FnOnce() + Send>;

/// Runs `test` on the one thread of this process that has an event loop: Slint takes one, and work done
/// elsewhere comes back to it.
pub fn on_event_loop(test: impl FnOnce() + Send + 'static) {
    static THREAD: LazyLock<Mutex<mpsc::Sender<Job>>> = LazyLock::new(|| {
        let (jobs, todo) = mpsc::channel::<Job>();
        std::thread::spawn(move || {
            i_slint_backend_testing::init_integration_test_with_system_time();
            for job in todo {
                job();
            }
        });
        Mutex::new(jobs)
    });
    let (done, result) = mpsc::channel();
    let job: Job = Box::new(move || {
        let _ = done.send(catch_unwind(AssertUnwindSafe(test)));
    });
    THREAD.lock().unwrap().send(job).unwrap();
    if let Err(panic) = result.recv().expect("the event loop's thread runs") {
        resume_unwind(panic);
    }
}

/// Runs the event loop until `done`, for 10 seconds at most.
pub fn run_until(done: impl Fn() -> bool + 'static) {
    let (started, met) = (
        Instant::now(),
        std::rc::Rc::new(std::cell::Cell::new(false)),
    );
    let (timer, seen) = (slint::Timer::default(), met.clone());
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(5),
        move || {
            seen.set(done());
            if seen.get() || started.elapsed() > Duration::from_secs(10) {
                slint::quit_event_loop().unwrap();
            }
        },
    );
    slint::run_event_loop().unwrap();
    assert!(met.get(), "it did not happen within 10 seconds");
}

/// A request the service got: "POST /v1/shares" and its body.
pub type Asked = Arc<Mutex<Vec<(String, serde_json::Value)>>>;

/// The window with its handlers, and a stand-in for the service that answers each request with `answer`
/// (nothing is a refusal) and keeps what it was asked.
pub fn window_with_service(
    rt: &tokio::runtime::Runtime,
    answer: fn(&str) -> Option<String>,
) -> (AppWindow, Arc<App>, Asked) {
    let ui = AppWindow::new().unwrap();
    ui.show().unwrap();
    let app = App::new(&ui, rt.handle());
    wire(&ui, &app);
    let (port, asked) = service(answer);
    *app.client.write().unwrap() = Some(client(rt, port));
    asked.lock().unwrap().clear();
    (ui, app, asked)
}

fn client(rt: &tokio::runtime::Runtime, port: u16) -> Client {
    static HOME: LazyLock<tempfile::TempDir> = LazyLock::new(|| {
        let home = tempfile::tempdir().unwrap();
        // SAFETY: Rust's own reads of the environment wait for this, and no test reads it in another way.
        unsafe { std::env::set_var("QUICFILES_HOME", home.path()) };
        home
    });
    LazyLock::force(&HOME);
    control::write(&ControlInfo {
        port,
        token: "test".into(),
        pid: 1,
    })
    .unwrap();
    rt.block_on(Client::connect(false)).unwrap().unwrap()
}

fn service(answer: fn(&str) -> Option<String>) -> (u16, Asked) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Asked::default();
    let log = asked.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let mut conn = BufReader::new(conn.unwrap());
            let mut line = String::new();
            conn.read_line(&mut line).unwrap();
            let request = line.rsplit_once(' ').unwrap_or_default().0.to_owned();
            let mut length = 0;
            loop {
                let mut header = String::new();
                conn.read_line(&mut header).unwrap();
                if header.trim().is_empty() {
                    break;
                }
                if let Some(n) = header.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            conn.read_exact(&mut body).unwrap();
            let body = serde_json::from_slice(&body).unwrap_or_default();
            log.lock().unwrap().push((request.clone(), body));
            let answer = match request.as_str() {
                "GET /v1/health" => Some(r#"{"version":"0.0.0","pid":1}"#.to_owned()),
                request => answer(request),
            };
            let (status, answer) = match answer {
                Some(answer) => ("200 OK", answer),
                None => ("400 Bad Request", r#"{"error":"refused"}"#.to_owned()),
            };
            write!(
                conn.get_mut(),
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            )
            .unwrap();
        }
    });
    (port, asked)
}

pub fn press(ui: &AppWindow, key: impl Into<SharedString>) {
    let text = key.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

/// How many elements a screen reader reads as `text`.
pub fn shown(ui: &AppWindow, text: &str) -> usize {
    ElementHandle::find_by_accessible_label(ui, text).count()
}

pub fn button(ui: &AppWindow, name: &str) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, name)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
}

/// Whether the button `name` can be used; nothing when it is not there.
pub fn enabled(ui: &AppWindow, name: &str) -> Option<bool> {
    button(ui, name)?.accessible_enabled()
}
