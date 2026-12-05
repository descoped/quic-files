//! The network link: a file served over HTTPS on this machine's own address, for a device on the same
//! network that has only curl (a router, a NAS, a server). Nothing goes through Cloudflare and no port is
//! opened in the router; a connection from outside the private address ranges is closed before the TLS
//! handshake.
//!
//! No authority signs a certificate for a private address, so each link gets a new key of its own, and the
//! curl command carries its fingerprint (`--pinnedpubkey`). curl checks that fingerprint even with `-k`,
//! which only skips the authority check: anything pretending to be this machine is refused before a byte
//! moves. The key lives in memory only, for as long as the link.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use axum::{
    extract::connect_info::Connected,
    serve::{IncomingStream, Listener},
};
use rcgen::PublicKeyData;
use sha2::{Digest, Sha256};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Semaphore, mpsc},
    task::JoinHandle,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self,
        pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer},
    },
    server::TlsStream,
};

use crate::util::is_public;

/// The longest a connection may take to finish the TLS handshake.
const HANDSHAKE: Duration = Duration::from_secs(10);

/// Handshakes under way at once; more connections than that wait their turn at the socket.
const HANDSHAKES: usize = 32;

/// This machine's address on its network: the one it goes out from. Refused when it is public, as the link
/// would then be open to the internet.
pub fn local_address() -> Result<IpAddr> {
    // Connecting a UDP socket sends nothing: it only picks the route, and with it the address.
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket
        .connect((Ipv4Addr::new(192, 0, 2, 1), 9))
        .map_err(|_| anyhow!("this computer is not connected to a network"))?;
    let ip = socket.local_addr()?.ip();
    if ip.is_unspecified() || ip.is_loopback() {
        bail!("this computer is not connected to a network");
    }
    if is_public(ip) {
        bail!(
            "this computer's address, {ip}, is a public one: a network link would be open to the \
             internet, so it is not made. Share a sealed link instead"
        );
    }
    Ok(ip)
}

/// One link's certificate and key, and the fingerprint curl pins.
pub struct Tls {
    acceptor: TlsAcceptor,
    pin: String,
}

impl Tls {
    /// A new key and a certificate for `ip`.
    pub fn new(ip: IpAddr) -> Result<Tls> {
        let key = rcgen::KeyPair::generate().context("cannot make a key")?;
        let mut params = rcgen::CertificateParams::new(vec![ip.to_string()])?;
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, "QuicFiles network link");
        let cert = params.self_signed(&key)?;
        let pin = format!(
            "sha256//{}",
            data_encoding::BASE64.encode(Sha256::digest(key.subject_public_key_info()).as_slice())
        );
        // ring, which iroh's direct transfers use too; rustls marks it deprecated only for lacking
        // post-quantum key exchange, which needs aws-lc-rs, a C library the Windows build does without.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
            )?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Tls {
            acceptor: TlsAcceptor::from(Arc::new(config)),
            pin,
        })
    }

    /// What `curl --pinnedpubkey` takes: `sha256//` and the key's SHA-256 in base64.
    pub fn pin(&self) -> &str {
        &self.pin
    }
}

/// Listens on one address and hands axum connections that came from a private address and finished the
/// TLS handshake. Handshakes run side by side, so one slow client holds up no one.
pub struct TlsListener {
    conns: mpsc::Receiver<(TlsStream<TcpStream>, SocketAddr)>,
    local: SocketAddr,
    accepting: JoinHandle<()>,
}

impl TlsListener {
    pub async fn bind(ip: IpAddr, tls: &Tls) -> Result<TlsListener> {
        let tcp = TcpListener::bind(SocketAddr::new(ip, 0))
            .await
            .with_context(|| format!("cannot listen on {ip}"))?;
        let local = tcp.local_addr()?;
        let (tx, conns) = mpsc::channel(HANDSHAKES);
        let accepting = tokio::spawn(accept(tcp, tls.acceptor.clone(), tx));
        Ok(TlsListener {
            conns,
            local,
            accepting,
        })
    }
}

impl Drop for TlsListener {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

async fn accept(
    tcp: TcpListener,
    acceptor: TlsAcceptor,
    tx: mpsc::Sender<(TlsStream<TcpStream>, SocketAddr)>,
) {
    let handshakes = Arc::new(Semaphore::new(HANDSHAKES));
    loop {
        let Ok(permit) = handshakes.clone().acquire_owned().await else {
            return;
        };
        let (stream, peer) = match tcp.accept().await {
            Ok(conn) => conn,
            // Out of file descriptors, say: wait a moment rather than spin.
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        // From outside the network: closed before anything is read.
        if is_public(peer.ip().to_canonical()) {
            continue;
        }
        let (acceptor, tx) = (acceptor.clone(), tx.clone());
        tokio::spawn(async move {
            let _permit = permit;
            if let Ok(Ok(tls)) = tokio::time::timeout(HANDSHAKE, acceptor.accept(stream)).await {
                let _ = tx.send((tls, peer)).await;
            }
        });
    }
}

impl Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.conns.recv().await {
            Some(conn) => conn,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.local)
    }
}

/// Who connected to a network link, for the downloads list.
#[derive(Debug, Clone, Copy)]
pub struct Peer(pub SocketAddr);

impl Connected<IncomingStream<'_, TlsListener>> for Peer {
    fn connect_info(stream: IncomingStream<'_, TlsListener>) -> Self {
        Peer(*stream.remote_addr())
    }
}

/// The command to paste into the other machine's terminal: it fetches the file into the folder it runs
/// in, checks this link's key, and fails on an error page rather than saving it. It downloads into a name
/// of this link's own (`<name>.quicfiles-<id>`) and gives the file its name only once all of it arrived: run
/// again after a break, it goes on from where it stopped, and it never resumes onto an older file that
/// happens to have the same name.
pub fn curl_command(url: &str, pin: &str, name: &str, id: &str) -> String {
    let part = shell_quote(&format!("{name}.quicfiles-{id}"));
    format!(
        "curl -fk --pinnedpubkey '{pin}' -C - -o {part} '{url}/download' && mv -f {part} {}",
        shell_quote(name)
    )
}

/// The same for Windows, in PowerShell or the Command Prompt: `curl.exe`, as `curl` in Windows PowerShell
/// is its own Invoke-WebRequest. Windows' curl checks the pin too (Schannel, since curl 7.58.1). One
/// command for both shells has no `&&` (Windows PowerShell 5.1 lacks it), so it cannot rename on success:
/// it writes the whole file again each time rather than resume onto whatever has the same name.
pub fn curl_command_windows(url: &str, pin: &str, name: &str) -> String {
    format!(
        "curl.exe -fk --pinnedpubkey \"{pin}\" -o {} \"{url}/download\"",
        windows_quote(name)
    )
}

/// `s` in double quotes for both PowerShell and the Command Prompt: what either would act on inside them
/// becomes `_`. That is `$` and `` ` `` in PowerShell, which also ends a string at a typographic double
/// quote (“ ” „), `%` in the Command Prompt, `"` in both, and control characters. So are `\`, `/` and `:`,
/// which would make curl write elsewhere than the folder the command runs in (the name is a file name,
/// never a path).
fn windows_quote(s: &str) -> String {
    let clean: String = s
        .chars()
        .map(|c| {
            if c.is_control()
                || matches!(
                    c,
                    '"' | '\u{201C}' | '\u{201D}' | '\u{201E}' | '$' | '`' | '%' | '\\' | '/' | ':'
                )
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    format!("\"{clean}\"")
}

/// `s` in single quotes for a POSIX shell; control characters, which a terminal could act on, become `_`.
fn shell_quote(s: &str) -> String {
    let clean: String = s
        .chars()
        .map(|c| if c.is_control() { '_' } else { c })
        .collect();
    format!("'{}'", clean.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_quoted_for_the_shell() {
        assert_eq!(shell_quote("Trip photos.zip"), "'Trip photos.zip'");
        assert_eq!(shell_quote("it's $(here).txt"), r"'it'\''s $(here).txt'");
        assert_eq!(shell_quote("a\nb"), "'a_b'");
        let cmd = curl_command("https://192.168.1.20:5000/ab", "sha256//x=", "f", "c3");
        assert_eq!(
            cmd,
            "curl -fk --pinnedpubkey 'sha256//x=' -C - -o 'f.quicfiles-c3' \
             'https://192.168.1.20:5000/ab/download' && mv -f 'f.quicfiles-c3' 'f'"
        );
        assert_eq!(
            curl_command_windows(
                "https://192.168.1.20:5000/ab",
                "sha256//x=",
                "it's $5 %PATH%.zip"
            ),
            "curl.exe -fk --pinnedpubkey \"sha256//x=\" -o \"it's _5 _PATH_.zip\" \
             \"https://192.168.1.20:5000/ab/download\""
        );
        // PowerShell ends a double-quoted string at a typographic quote too, which would let a name run
        // a command; a backslash, slash or colon would let curl write outside the folder.
        assert_eq!(windows_quote("a\u{201D};calc;#.zip"), "\"a_;calc;#.zip\"");
        assert_eq!(windows_quote("\u{201C}Report\u{201E}.pdf"), "\"_Report_.pdf\"");
        assert_eq!(
            windows_quote(r"..\..\Startup\x.bat"),
            "\".._.._Startup_x.bat\""
        );
        assert_eq!(windows_quote("27: specs/v2.pdf"), "\"27_ specs_v2.pdf\"");
    }

    #[test]
    fn every_link_has_a_key_of_its_own() {
        let ip = IpAddr::from([127, 0, 0, 1]);
        let (a, b) = (Tls::new(ip).unwrap(), Tls::new(ip).unwrap());
        assert!(a.pin().starts_with("sha256//") && a.pin().len() == 8 + 44);
        assert_ne!(a.pin(), b.pin());
    }

    /// The command as it is copied: curl gets the file from this link's key only, and run again after it
    /// broke off, goes on from where it stopped and counts as one download.
    #[tokio::test]
    async fn curl_takes_the_file_from_this_key_only_and_resumes() {
        use crate::{server, source::Source};
        use std::future::IntoFuture;
        use std::sync::atomic::Ordering;
        use tokio::process::Command;

        if Command::new("curl")
            .arg("--version")
            .output()
            .await
            .is_err()
        {
            eprintln!("no curl here: skipped");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("firmware.bin");
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        let source = Source::prepare(&path, dir.path(), &[]).unwrap();
        let (events, _) = tokio::sync::broadcast::channel(64);
        let share = Arc::new(server::Share::new(
            "t".into(),
            source,
            "0".repeat(64),
            "tok".into(),
            1,
            u64::MAX,
            None,
            "s".into(),
            true,
            events,
            None,
        ));
        let ip = IpAddr::from([127, 0, 0, 1]);
        let tls = Tls::new(ip).unwrap();
        let listener = TlsListener::bind(ip, &tls).await.unwrap();
        let url = format!("https://{}/tok", listener.local_addr().unwrap());
        tokio::spawn(
            axum::serve(
                listener,
                server::router(share.clone()).into_make_service_with_connect_info::<Peer>(),
            )
            .into_future(),
        );

        let out = tempfile::tempdir().unwrap();
        let run = |cmd: String| {
            let out = out.path().to_owned();
            async move {
                Command::new("sh")
                    .arg("-c")
                    .arg(cmd)
                    .current_dir(out)
                    .output()
                    .await
                    .unwrap()
            }
        };
        // Another key, as a machine pretending to be this one would have: refused, nothing saved.
        let other = Tls::new(ip).unwrap();
        let refused = run(curl_command(&url, other.pin(), "got.bin", "t1")).await;
        // 90: CURLE_SSL_PINNEDPUBKEYNOTMATCH.
        assert_eq!(
            refused.status.code(),
            Some(90),
            "{}",
            String::from_utf8_lossy(&refused.stderr)
        );
        assert!(!out.path().join("got.bin").exists());
        assert!(!out.path().join("got.bin.quicfiles-t1").exists());

        // An older file of the same name is in the folder, and this link's download broke off after
        // 100 kB; the same command again goes on from there and replaces the older file whole.
        std::fs::write(out.path().join("got.bin"), vec![9u8; 200_000]).unwrap();
        std::fs::write(out.path().join("got.bin.quicfiles-t1"), &data[..100_000]).unwrap();
        let got = run(curl_command(&url, tls.pin(), "got.bin", "t1")).await;
        assert!(
            got.status.success(),
            "{}",
            String::from_utf8_lossy(&got.stderr)
        );
        assert_eq!(std::fs::read(out.path().join("got.bin")).unwrap(), data);
        assert!(!out.path().join("got.bin.quicfiles-t1").exists());
        assert_eq!(share.completed.load(Ordering::SeqCst), 1);
    }
}
