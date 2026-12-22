//! The receiving side: connects to the sender named in a transfer key and shows the verification code, or takes
//! what a contact pushes. Either way each file is saved only after its checksum matches, and an interrupted
//! file resumes from where it stopped.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use iroh::Endpoint;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc::UnboundedSender,
};

use crate::{
    ALPN,
    manifest::{FileEntry, Manifest, hash_file},
    node::{DECLINED, IncomingPush, Stream, deliver},
    transfer_key::TransferKey,
    verification_code,
    wire::{self, Request, Response},
};

/// How long to try to reach the sender before saying it cannot be reached.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// What is added to a file's name while it arrives; it gets its real name once checked.
const PART: &str = ".quicfiles-part";

#[derive(Debug, Clone)]
pub enum ReceiveEvent {
    /// Connected. The recipient should read this code to the sender, who confirms it.
    Code { code: String },
    /// File `index` has `offset` bytes so far.
    Progress { index: usize, offset: u64 },
    /// File `index` arrived and its checksum matched.
    Verified { index: usize },
}

/// Fetches what the transfer key's sender offers into `dest`, connecting from `ep`. `accept` sees the offer first
/// and may decline it. Returns where it was saved (the file, or the folder), or None when declined.
pub async fn receive<F: Future<Output = bool>>(
    ep: &Endpoint,
    transfer_key: &TransferKey,
    dest: &Path,
    accept: impl FnOnce(Manifest) -> F,
    events: UnboundedSender<ReceiveEvent>,
) -> Result<Option<PathBuf>> {
    let conn = match tokio::time::timeout(
        CONNECT_TIMEOUT,
        ep.connect(transfer_key.endpoint_addr(), ALPN),
    )
    .await
    {
        Ok(Ok(conn)) => conn,
        Ok(Err(e)) => bail!("could not reach the sender directly: {e}"),
        Err(_) => bail!(
            "could not reach the sender directly within {} seconds. Both of you may be behind networks \
             that refuse incoming connections; with nobody in between, one side has to be reachable",
            CONNECT_TIMEOUT.as_secs()
        ),
    };
    let (mut tx, mut rx) = conn.open_bi().await?;
    wire::write(
        &mut tx,
        &Request::Hello {
            token: data_encoding::HEXLOWER.encode(&transfer_key.token),
        },
    )
    .await?;

    // A sender that does not know this machine asks its owner to confirm the code, and sends the challenge
    // it is made with; one that trusts it (a contact of the sender's) offers at once.
    let mut answer = wire::read(&mut rx).await?;
    if let Response::Challenge { challenge } = &answer {
        let _ = events.send(ReceiveEvent::Code {
            code: verification_code(
                &transfer_key.token,
                &transfer_key.sender,
                &ep.id(),
                &crate::wire::challenge(challenge)?,
            ),
        });
        answer = wire::read(&mut rx).await?;
    }
    let manifest = match answer {
        Response::Offer { manifest } => manifest,
        Response::Refused { reason } => bail!("the sender refused: {reason}"),
        Response::Challenge { .. } => bail!("the sender asked twice"),
        Response::Data { .. } => bail!("the sender sent data before an offer"),
    };
    manifest.check()?;
    let mut stream = Stream { conn, tx, rx };
    if !accept(manifest.clone()).await {
        decline(stream).await;
        return Ok(None);
    }
    let saved = fetch(&manifest, dest, &mut stream, &events).await?;
    Ok(Some(saved))
}

impl IncomingPush {
    /// Takes the files into `dest`. Returns where they were saved: the file, or the folder.
    pub async fn accept(
        mut self,
        dest: &Path,
        events: UnboundedSender<ReceiveEvent>,
    ) -> Result<PathBuf> {
        self.manifest.check()?;
        fetch(&self.manifest, dest, &mut self.stream, &events).await
    }

    /// Tells the contact no, and closes.
    pub async fn decline(self) {
        decline(self.stream).await;
    }
}

/// Says no to what was offered, and closes.
async fn decline(mut stream: Stream) {
    if wire::write(&mut stream.tx, &Request::Decline).await.is_ok() {
        deliver(&mut stream.tx).await;
    }
    stream.conn.close(0u32.into(), DECLINED);
}

/// Whether `path` is a file of `size` bytes itself: not a folder, nor a link to a file elsewhere.
fn is_file_of(path: &Path, size: u64) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == size)
}

/// Whether `entry` is at `target` already, whole. One that cannot be read counts as another file, and stays.
async fn is_here(target: &Path, entry: &FileEntry) -> Result<bool> {
    let (target, entry) = (target.to_owned(), entry.clone());
    Ok(tokio::task::spawn_blocking(move || {
        is_file_of(&target, entry.size) && hash_file(&target).is_ok_and(|hash| hash == entry.hash)
    })
    .await?)
}

/// Refuses at once when the disk cannot hold what is still to come (less what an earlier try left), rather
/// than fill it and fail half way. Space is kept free beyond it too, as much as for the zip of a shared folder.
/// It waits for the disk, which may be a slow one on the network.
fn check_space(manifest: &Manifest, root: &Path, dest: &Path) -> Result<()> {
    const MARGIN: u64 = 512 << 20;
    let needed: u64 = manifest
        .files
        .iter()
        .map(|entry| {
            let target = entry
                .path
                .split('/')
                .fold(root.to_owned(), |p, part| p.join(part));
            let have = if is_file_of(&target, entry.size) {
                entry.size
            } else {
                std::fs::metadata(part_name(&target, &entry.hash)).map_or(0, |m| m.len())
            };
            entry.size.saturating_sub(have)
        })
        .sum();
    if let Ok(free) = fs4::available_space(dest)
        && free < needed.saturating_add(MARGIN)
    {
        bail!(
            "not enough free space in {}: {} MB is still to come and {} MB is free",
            dest.display(),
            needed.div_ceil(1 << 20),
            free >> 20
        );
    }
    Ok(())
}

/// Fetches every file of `manifest` that is not already here and whole, checks each, and puts it in place.
async fn fetch(
    manifest: &Manifest,
    dest: &Path,
    stream: &mut Stream,
    events: &UnboundedSender<ReceiveEvent>,
) -> Result<PathBuf> {
    let (tx, rx) = (&mut stream.tx, &mut stream.rx);
    let root = if manifest.folder {
        dest.join(&manifest.name)
    } else {
        dest.to_owned()
    };
    {
        let (manifest, root, dest) = (manifest.clone(), root.clone(), dest.to_owned());
        tokio::task::spawn_blocking(move || check_space(&manifest, &root, &dest)).await??;
    }
    // Where the first file ended up: its own name, or "name (2)" beside another file of that name.
    let mut first: Option<PathBuf> = None;
    for (index, entry) in manifest.files.iter().enumerate() {
        let target = entry
            .path
            .split('/')
            .fold(root.clone(), |p, part| p.join(part));
        if let Some(dir) = target.parent() {
            refuse_links(dest, dir).await?;
            tokio::fs::create_dir_all(dir).await?;
        }
        // Already here and whole, from an earlier try: nothing to fetch.
        if is_here(&target, entry).await? {
            first.get_or_insert(target);
            let _ = events.send(ReceiveEvent::Verified { index });
            continue;
        }
        let part = part_name(&target, &entry.hash);
        refuse_links(dest, &part).await?;
        let mut offset = tokio::fs::metadata(&part).await.map_or(0, |m| m.len());
        if offset > entry.size {
            offset = 0;
        }
        wire::write(tx, &Request::Get { index, offset }).await?;
        let len = match wire::read(rx).await? {
            Response::Data { len } => len,
            Response::Refused { reason } => bail!("the sender refused: {reason}"),
            _ => bail!("the sender did not send {}", entry.path),
        };
        if len != entry.size - offset {
            bail!("the sender sent a different length for {}", entry.path);
        }
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(offset > 0)
            .truncate(offset == 0)
            .open(&part)
            .await
            .with_context(|| format!("cannot write {}", part.display()))?;
        let mut buf = vec![0u8; 256 << 10];
        let mut got = 0;
        while got < len {
            let want = usize::try_from((len - got).min(buf.len() as u64))?;
            let n = AsyncReadExt::read(rx, &mut buf[..want]).await?;
            if n == 0 {
                bail!(
                    "the connection ended in the middle of {}; try again to resume",
                    entry.path
                );
            }
            file.write_all(&buf[..n]).await?;
            got += n as u64;
            let _ = events.send(ReceiveEvent::Progress {
                index,
                offset: offset + got,
            });
        }
        file.flush().await?;
        file.sync_all().await?;
        drop(file);
        if hash_of(&part).await? != entry.hash {
            let _ = tokio::fs::remove_file(&part).await;
            bail!(
                "{} arrived damaged and was thrown away; try again to fetch it anew",
                entry.path
            );
        }
        let place = free_name(&target);
        tokio::fs::rename(&part, &place).await?;
        first.get_or_insert(place);
        let _ = events.send(ReceiveEvent::Verified { index });
    }
    wire::write(tx, &Request::Done).await?;
    let _ = tx.finish();
    let _ = tokio::time::timeout(Duration::from_secs(5), rx.read_to_end(1024)).await;
    stream.conn.close(0u32.into(), b"done");
    Ok(match first {
        Some(file) if !manifest.folder => file,
        _ => root,
    })
}

async fn hash_of(path: &Path) -> Result<String> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || hash_file(&path)).await?
}

/// Where `target` is fetched to until it is whole: "name.<hash>.quicfiles-part". The start of the file's
/// hash means only a part of this same file is resumed, never one left by another file of the same name.
fn part_name(target: &Path, hash: &str) -> PathBuf {
    let suffix = format!(".{}{PART}", &hash[..hash.len().min(8)]);
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    target.with_file_name(fitted(&name, &suffix))
}

/// `name` and then `suffix`, the name cut short, on a character, so that the whole stays within the 255 bytes
/// a file name may have.
fn fitted(name: &str, suffix: &str) -> String {
    let mut cut = name.len().min(255usize.saturating_sub(suffix.len()));
    while !name.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{suffix}", &name[..cut])
}

/// Fails when anything between `dest` and `path` is a symbolic link: writing through one would put a
/// received file outside the folder it was accepted into. `dest` itself is the owner's choice, link or not.
async fn refuse_links(dest: &Path, path: &Path) -> Result<()> {
    let mut at = dest.to_owned();
    for part in path.strip_prefix(dest)?.components() {
        at.push(part);
        if tokio::fs::symlink_metadata(&at)
            .await
            .is_ok_and(|m| m.is_symlink())
        {
            bail!(
                "{} is a symbolic link, so nothing is written through it; move it away and try again",
                at.display()
            );
        }
    }
    Ok(())
}

/// `path`, or "name (2).ext" and so on when something different is there already: nothing is overwritten.
fn free_name(path: &Path) -> PathBuf {
    // A link is something too, also one that leads nowhere.
    let is_free = |p: &Path| std::fs::symlink_metadata(p).is_err();
    if is_free(path) {
        return path.to_owned();
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // The extension stays whole, unless it is so long that it is none.
    let dot = name.rfind('.').filter(|at| *at > 0 && name.len() - at < 64);
    let (stem, ext) = name.split_at(dot.unwrap_or(name.len()));
    (2..)
        .map(|n| path.with_file_name(fitted(stem, &format!(" ({n}){ext}"))))
        .find(|p| is_free(p))
        .expect("some name is free")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{Listen, Node};
    use iroh::SecretKey;

    /// How a sender breaks the protocol, or not.
    #[derive(Debug, Clone, Copy)]
    enum Sends {
        /// What it offered.
        Honestly,
        /// The length it said, with one bit flipped at the end.
        Damaged,
        /// One byte more than it said it would.
        LongerThanSaid,
        /// The first this many bytes, then it hangs up.
        CutOffAfter(usize),
        /// A refusal where the file should be.
        Nothing,
    }

    /// Fetches `content`, offered as "report.pdf", from a sender that `sends` as told, into `dest`. Returns
    /// what the receiver made of it, and the offsets it asked for the file from.
    async fn fetch_from(
        sends: Sends,
        content: &[u8],
        dest: &Path,
    ) -> (Result<Option<PathBuf>>, Vec<u64>) {
        let listen = Listen {
            loopback: true,
            ..Listen::default()
        };
        let (sender, _) = Node::bind(SecretKey::generate(), &listen).await.unwrap();
        let (receiver, _) = Node::bind(SecretKey::generate(), &listen).await.unwrap();
        let mut route = sender.offer().unwrap();
        let key = TransferKey {
            sender: sender.id(),
            addrs: sender.addrs(),
            token: route.token,
        };
        let manifest = Manifest {
            name: "report.pdf".into(),
            folder: false,
            files: vec![FileEntry {
                path: "report.pdf".into(),
                size: content.len() as u64,
                hash: blake3::hash(content).to_hex().to_string(),
            }],
        };
        let content = content.to_vec();
        let serving = tokio::spawn(async move {
            let mut asked = Vec::new();
            let Some(mut visitor) = route.incoming.recv().await else {
                return asked;
            };
            let s = &mut visitor.stream;
            wire::write(&mut s.tx, &Response::Offer { manifest })
                .await
                .unwrap();
            while let Ok(request) = wire::read::<Request>(&mut s.rx).await {
                let Request::Get { offset, .. } = request else {
                    break;
                };
                asked.push(offset);
                let mut body = content[usize::try_from(offset).unwrap()..].to_vec();
                let mut said = body.len() as u64;
                match sends {
                    Sends::Honestly => {}
                    Sends::Damaged => *body.last_mut().unwrap() ^= 1,
                    Sends::LongerThanSaid => said -= 1,
                    Sends::CutOffAfter(n) => body.truncate(n),
                    Sends::Nothing => {
                        let reason = "no".into();
                        wire::write(&mut s.tx, &Response::Refused { reason })
                            .await
                            .unwrap();
                        break;
                    }
                }
                wire::write(&mut s.tx, &Response::Data { len: said })
                    .await
                    .unwrap();
                s.tx.write_all(&body).await.unwrap();
                if matches!(sends, Sends::CutOffAfter(_)) {
                    break;
                }
            }
            let _ = s.tx.finish();
            let _ = tokio::time::timeout(Duration::from_secs(5), s.conn.closed()).await;
            asked
        });
        let (events, _) = tokio::sync::mpsc::unbounded_channel();
        let got = receive(receiver.endpoint(), &key, dest, |_| async { true }, events).await;
        receiver.close().await;
        let asked = serving.await.unwrap();
        sender.close().await;
        (got, asked)
    }

    fn content() -> Vec<u8> {
        (0..1_000_000u32).map(|i| (i % 251) as u8).collect()
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// A file that does not match its checksum is never saved under its name: it is thrown away, part and
    /// all, and the next try fetches it anew from the start.
    #[tokio::test]
    async fn a_damaged_file_is_thrown_away_and_fetched_anew() {
        let dest = tempfile::tempdir().unwrap();
        let content = content();
        let (got, _) = fetch_from(Sends::Damaged, &content, dest.path()).await;
        assert!(got.unwrap_err().to_string().contains("arrived damaged"));
        assert!(
            names_in(dest.path()).is_empty(),
            "{:?}",
            names_in(dest.path())
        );

        let (got, asked) = fetch_from(Sends::Honestly, &content, dest.path()).await;
        assert_eq!(got.unwrap().unwrap(), dest.path().join("report.pdf"));
        assert_eq!(asked, [0]);
        assert_eq!(
            std::fs::read(dest.path().join("report.pdf")).unwrap(),
            content
        );
    }

    /// A sender that does not keep to what it said, sending more than it announced or no data at all, is
    /// refused, and nothing is saved under the file's name.
    #[tokio::test]
    async fn a_sender_that_breaks_its_word_is_refused() {
        for (sends, says) in [
            (Sends::LongerThanSaid, "a different length"),
            (Sends::Nothing, "the sender refused: no"),
        ] {
            let dest = tempfile::tempdir().unwrap();
            let (got, _) = fetch_from(sends, &content(), dest.path()).await;
            let err = got.unwrap_err().to_string();
            assert!(err.contains(says), "{sends:?}: {err}");
            assert!(!dest.path().join("report.pdf").exists(), "{sends:?}");
        }
    }

    /// A transfer cut off in the middle keeps what arrived, and the next try asks for the rest only. The
    /// file gets its name once all of it is here and checked.
    #[tokio::test]
    async fn a_cut_off_file_resumes_where_it_stopped() {
        let dest = tempfile::tempdir().unwrap();
        let content = content();
        let (got, _) = fetch_from(Sends::CutOffAfter(300_000), &content, dest.path()).await;
        assert!(got.unwrap_err().to_string().contains("in the middle"));
        let part = part_name(
            &dest.path().join("report.pdf"),
            &blake3::hash(&content).to_hex(),
        );
        assert_eq!(std::fs::metadata(&part).unwrap().len(), 300_000);
        assert!(!dest.path().join("report.pdf").exists());

        let (got, asked) = fetch_from(Sends::Honestly, &content, dest.path()).await;
        assert_eq!(asked, [300_000]);
        assert_eq!(std::fs::read(got.unwrap().unwrap()).unwrap(), content);
        assert!(!part.exists());
    }

    /// A part longer than the file itself cannot be a start of it: the file is fetched from the beginning.
    #[tokio::test]
    async fn a_part_longer_than_the_file_starts_over() {
        let dest = tempfile::tempdir().unwrap();
        let content = content();
        let part = part_name(
            &dest.path().join("report.pdf"),
            &blake3::hash(&content).to_hex(),
        );
        std::fs::write(&part, vec![0u8; content.len() + 10]).unwrap();
        let (got, asked) = fetch_from(Sends::Honestly, &content, dest.path()).await;
        assert_eq!(asked, [0]);
        assert_eq!(std::fs::read(got.unwrap().unwrap()).unwrap(), content);
        assert_eq!(names_in(dest.path()), ["report.pdf"]);
    }

    /// A folder with the file's name is left alone and the file is saved beside it, also when it comes in two
    /// tries: the second still finds the part the first one left.
    #[tokio::test]
    async fn a_folder_of_the_same_name_is_left_alone() {
        let dest = tempfile::tempdir().unwrap();
        let content = content();
        std::fs::create_dir(dest.path().join("report.pdf")).unwrap();
        let (got, _) = fetch_from(Sends::CutOffAfter(300_000), &content, dest.path()).await;
        assert!(got.unwrap_err().to_string().contains("in the middle"));

        let (got, asked) = fetch_from(Sends::Honestly, &content, dest.path()).await;
        let saved = got.unwrap().unwrap();
        assert_eq!(asked, [300_000]);
        assert_eq!(saved, dest.path().join("report (2).pdf"));
        assert_eq!(std::fs::read(saved).unwrap(), content);
        assert!(dest.path().join("report.pdf").is_dir());
        assert_eq!(names_in(dest.path()), ["report (2).pdf", "report.pdf"]);
    }

    /// A link with the file's name is not the file, whether it leads to the same content elsewhere or nowhere:
    /// it stays as it is, and the file is saved beside it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_of_the_same_name_is_left_alone() {
        let outside = tempfile::tempdir().unwrap();
        let content = content();
        let same = outside.path().join("same.pdf");
        std::fs::write(&same, &content).unwrap();
        for aim in [same, outside.path().join("nothing")] {
            let dest = tempfile::tempdir().unwrap();
            let link = dest.path().join("report.pdf");
            std::os::unix::fs::symlink(&aim, &link).unwrap();
            let (got, _) = fetch_from(Sends::Honestly, &content, dest.path()).await;
            assert_eq!(got.unwrap().unwrap(), dest.path().join("report (2).pdf"));
            assert_eq!(std::fs::read_link(&link).unwrap(), aim);
        }
    }

    /// The same file, already here and whole, is not fetched again, nor saved a second time beside itself.
    #[tokio::test]
    async fn a_file_already_here_and_whole_is_not_fetched_again() {
        let dest = tempfile::tempdir().unwrap();
        let content = content();
        std::fs::write(dest.path().join("report.pdf"), &content).unwrap();
        let (got, asked) = fetch_from(Sends::Honestly, &content, dest.path()).await;
        assert!(asked.is_empty(), "{asked:?}");
        assert_eq!(got.unwrap().unwrap(), dest.path().join("report.pdf"));
        assert_eq!(names_in(dest.path()), ["report.pdf"]);
    }

    /// A name as long as a file name may be, taken already: the name beside it is cut to fit, on a character,
    /// and keeps its extension.
    #[test]
    fn a_long_name_that_is_taken_still_gets_one_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        for (name, beside) in [
            (
                format!("{}ø.bin", "x".repeat(249)),
                format!("{} (2).bin", "x".repeat(247)),
            ),
            (
                format!("{}øøø.bin", "x".repeat(245)),
                format!("{}ø (2).bin", "x".repeat(245)),
            ),
            (
                format!("a.{}", "x".repeat(253)),
                format!("a.{} (2)", "x".repeat(249)),
            ),
        ] {
            assert_eq!(name.len(), 255);
            let taken = dir.path().join(&name);
            std::fs::write(&taken, "old").unwrap();
            let free = free_name(&taken);
            assert_eq!(free, dir.path().join(beside));
            std::fs::write(&free, "new").unwrap();
            assert_eq!(std::fs::read_to_string(&taken).unwrap(), "old");
        }
    }

    #[test]
    fn a_part_name_is_of_this_file_and_fits() {
        let part = part_name(Path::new("/in/report.pdf"), "ab12cd34ef");
        assert_eq!(part, Path::new("/in/report.pdf.ab12cd34.quicfiles-part"));
        // A name of 250 bytes, with a two-byte character where it must be cut, still gets a part name.
        let long = format!("{}ø.bin", "x".repeat(225));
        let part = part_name(&Path::new("/in").join(&long), "ab12cd34ef");
        let name = part.file_name().unwrap().to_str().unwrap();
        assert!(name.len() <= 255 && name.ends_with(".ab12cd34.quicfiles-part"));
        assert!(name.starts_with(&"x".repeat(225)));
    }
}
