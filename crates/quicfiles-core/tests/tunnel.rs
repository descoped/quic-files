//! The Cloudflare tunnel, with a stand-in for cloudflared that prints what the real one does. A test binary
//! of its own: it sets `QUICFILES_CLOUDFLARED`, which no other test may see change while it runs.
#![cfg(unix)]

use std::{
    net::UdpSocket,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use quicfiles_core::{
    api::{CreateShare, EndReason, Event},
    engine, tunnel,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::broadcast,
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

const URL: &str = "https://quiet-river-1234.trycloudflare.com";

/// A cloudflared that writes its arguments and process id into `dir`, prints `lines` to stderr as the
/// real one logs, and then runs on, or exits when `exits` is set.
fn fake(dir: &Path, lines: &[&str], exits: bool) {
    let print: String = lines.iter().map(|l| format!("echo '{l}' >&2\n")).collect();
    let end = if exits { "exit 1" } else { "exec sleep 600" };
    let script = format!(
        "#!/bin/sh\necho \"$@\" > '{d}/args'\necho $$ > '{d}/pid'\n{print}{end}\n",
        d = dir.display()
    );
    let path = dir.join("cloudflared");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: the only test in this binary, so no other thread reads the environment meanwhile.
    unsafe { std::env::set_var("QUICFILES_CLOUDFLARED", &path) };
}

/// A name server that holds every name asked for once `published` is set, and none before.
fn name_server(published: Arc<AtomicBool>) {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = socket.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        let mut buf = [0; 512];
        while let Ok((len, from)) = socket.recv_from(&mut buf) {
            let known = published.load(Ordering::SeqCst);
            // An answer with authority: one address, or NXDOMAIN.
            buf[2] = 0x84;
            (buf[3], buf[7]) = if known { (0, 1) } else { (3, 0) };
            let _ = socket.send_to(&buf[..len], from);
        }
    });
    // SAFETY: as in `fake`.
    unsafe { std::env::set_var("QUICFILES_NAME_SERVERS", addr) };
}

fn running(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

async fn get(port: &str, path: &str) -> Option<(u16, String)> {
    let mut conn = tokio::net::TcpStream::connect(format!("127.0.0.1:{port}"))
        .await
        .ok()?;
    conn.write_all(
        format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .await
    .ok()?;
    let mut raw = String::new();
    conn.read_to_string(&mut raw).await.ok()?;
    Some((raw[9..12].parse().ok()?, raw))
}

#[tokio::test]
async fn the_tunnel_comes_up_lingers_and_goes() {
    let dir = tempfile::tempdir().unwrap();
    let published = Arc::new(AtomicBool::new(true));
    name_server(published.clone());
    let up = [
        "INF Requesting new quick Tunnel on trycloudflare.com...",
        "INF Your quick Tunnel has been created! Visit it at:",
        "INF |  https://quiet-river-1234.trycloudflare.com  |",
        "INF Registered tunnel connection connIndex=0 location=osl01",
    ];

    // The URL it prints, to the local server, with email access when asked for.
    fake(dir.path(), &up, false);
    let local = "127.0.0.1:4321".parse().unwrap();
    let (url, child) = tunnel::open(local, &["a@example.com".into(), "*@example.org".into()])
        .await
        .unwrap();
    assert_eq!(url, URL);
    let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
    assert_eq!(
        args.trim(),
        "tunnel --no-autoupdate --url http://127.0.0.1:4321 --allowed-mail a@example.com,*@example.org"
    );
    let pid = std::fs::read_to_string(dir.path().join("pid")).unwrap();
    drop(child);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!running(&pid), "a dropped tunnel keeps cloudflared running");

    // One that gives up says why, in its own words.
    fake(
        dir.path(),
        &["ERR failed to request quick Tunnel: 429 Too Many Requests"],
        true,
    );
    let err = format!("{:#}", tunnel::open(local, &[]).await.unwrap_err());
    assert!(err.contains("429 Too Many Requests"), "{err}");

    // One that prints its URL and exits before the tunnel connects gives a link that leads nowhere: refused.
    fake(dir.path(), &up[..3], true);
    let err = format!("{:#}", tunnel::open(local, &[]).await.unwrap_err());
    assert!(err.contains("Requesting new quick Tunnel"), "{err}");

    // One that exits while the link is shared: the link leads nowhere now, so the share ends at once, as
    // failed, rather than look shared until it expires.
    fake(dir.path(), &up, true);
    let folder = dir.path().join("Trip");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), "hello").unwrap();
    let zips = dir.path().join("zips");
    std::fs::create_dir_all(&zips).unwrap();
    let req = CreateShare {
        path: folder,
        expires_secs: 3600,
        max_downloads: 1,
        allow: Vec::new(),
        passphrase: None,
        local: false,
        include: Vec::new(),
        open: false,
        network: false,
    };
    let (events, _) = broadcast::channel(64);
    let (parent, tasks) = (CancellationToken::new(), TaskTracker::new());
    let (_share, task) = engine::start(req, "s0".into(), zips.clone(), events, &parent, &tasks)
        .await
        .unwrap();
    let reason = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("the share ends when cloudflared exits")
        .unwrap();
    assert_eq!(reason, EndReason::Failed);
    assert_eq!(
        std::fs::read_dir(&zips).unwrap().count(),
        0,
        "the zip is left"
    );

    // A share through the tunnel: once it ends, the link says so for a while instead of Cloudflare's
    // "Bad gateway", and quitting takes the tunnel down and waits until cloudflared has exited.
    fake(dir.path(), &up, false);
    let file = dir.path().join("a.bin");
    std::fs::write(&file, [1u8; 100]).unwrap();
    let req = CreateShare {
        path: file,
        expires_secs: 3600,
        max_downloads: 1,
        allow: Vec::new(),
        passphrase: None,
        local: false,
        include: Vec::new(),
        open: false,
        network: false,
    };
    let (events, _) = broadcast::channel(64);
    let (parent, tasks) = (CancellationToken::new(), TaskTracker::new());
    let (share, task) = engine::start(
        req.clone(),
        "s1".into(),
        dir.path().into(),
        events,
        &parent,
        &tasks,
    )
    .await
    .unwrap();
    assert!(!share.info().pending, "its name is published");
    let link = share.info().link;
    assert!(
        link.starts_with(&format!("{URL}/")) && link.contains('#'),
        "{link}"
    );
    let token = link[URL.len()..].split('#').next().unwrap().to_owned();
    let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
    let port = args.split("127.0.0.1:").nth(1).unwrap().trim().to_owned();
    let pid = std::fs::read_to_string(dir.path().join("pid")).unwrap();
    assert_eq!(get(&port, &token).await.unwrap().0, 200);

    share.stop();
    assert_eq!(task.await.unwrap(), EndReason::Stopped);
    let mut ended = None;
    for _ in 0..50 {
        ended = get(&port, &token).await;
        if ended.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (status, page) = ended.expect("the link answers after it ended");
    assert_eq!(status, 410);
    assert!(page.contains("This link was stopped"), "{page}");
    assert_eq!(get(&port, "/guess").await.unwrap().0, 404);
    assert!(running(&pid), "the tunnel lingers");

    parent.cancel();
    tasks.close();
    tokio::time::timeout(Duration::from_secs(5), tasks.wait())
        .await
        .expect("the lingering tunnel ends when the service quits");
    assert!(!running(&pid), "cloudflared outlives the service");
    assert!(get(&port, &token).await.is_none());

    // Connected, but Cloudflare has not published its name: the link is given as pending, and told of once it
    // opens.
    published.store(false, Ordering::SeqCst);
    let (events, mut news) = broadcast::channel(64);
    let (parent, tasks) = (CancellationToken::new(), TaskTracker::new());
    let (share, task) = engine::start(req, "s2".into(), dir.path().into(), events, &parent, &tasks)
        .await
        .unwrap();
    assert!(share.info().pending);
    assert!(
        matches!(news.recv().await.unwrap(), Event::ShareStarted { share } if share.pending),
        "the apps are told it is pending"
    );
    published.store(true, Ordering::SeqCst);
    let ready = tokio::time::timeout(Duration::from_secs(10), news.recv())
        .await
        .expect("the link's name is looked for again")
        .unwrap();
    assert!(matches!(ready, Event::LinkReady { id } if id == "s2"));
    assert!(!share.info().pending);
    parent.cancel();
    assert_eq!(task.await.unwrap(), EndReason::Stopped);
    tasks.close();
    tasks.wait().await;
}
