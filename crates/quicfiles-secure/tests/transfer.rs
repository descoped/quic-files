//! Two machines in one process, each its own node, connected directly over QUIC on this machine.

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use iroh::SecretKey;
use quicfiles_secure::{
    IncomingPush, Inviting, Listen, Node, Paired, PushTo, ReceiveEvent, SendEvent, Sender,
    TransferKey, join, receive,
};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

fn folder(root: &Path) -> std::path::PathBuf {
    let trip = root.join("Trip");
    std::fs::create_dir_all(trip.join("day 1")).unwrap();
    std::fs::write(
        trip.join("day 1/big.bin"),
        (0..3_000_000u32).map(|i| i as u8).collect::<Vec<_>>(),
    )
    .unwrap();
    std::fs::write(trip.join("notes.txt"), "hello").unwrap();
    trip
}

async fn node() -> (Arc<Node>, UnboundedReceiver<IncomingPush>) {
    // On loopback: the tests never listen on the network, nor ask the firewall to let them.
    let listen = Listen {
        loopback: true,
        ..Listen::default()
    };
    let bound = Node::bind(SecretKey::generate(), &listen).await.unwrap();
    assert!(bound.0.addrs().iter().all(|a| a.ip().is_loopback()));
    bound
}

#[tokio::test]
async fn sends_a_folder_and_resumes_a_part() {
    let dir = tempfile::tempdir().unwrap();
    let trip = folder(dir.path());
    let dest = dir.path().join("inbox");
    std::fs::create_dir_all(dest.join("Trip/day 1")).unwrap();
    // Half of the big file is already here, from an interrupted try, under a part name that carries the
    // start of its hash.
    let big = std::fs::read(trip.join("day 1/big.bin")).unwrap();
    let part = format!(
        "day 1/big.bin.{}.quicfiles-part",
        &blake3::hash(&big).to_hex()[..8]
    );
    std::fs::write(dest.join("Trip").join(&part), &big[..1_500_000]).unwrap();
    // A part of another file of the same name is left alone, not resumed.
    std::fs::write(
        dest.join("Trip/day 1/big.bin.00000000.quicfiles-part"),
        b"something else",
    )
    .unwrap();

    let (sending_node, _) = node().await;
    let (receiving_node, _) = node().await;
    let sender = Sender::prepare(&sending_node, &trip, &[]).await.unwrap();
    let transfer_key: TransferKey = sender.transfer_key().to_string().parse().unwrap();
    let (stx, mut srx) = unbounded_channel();
    let sending = tokio::spawn(sender.run(|_code| async { true }, stx));

    let (rtx, mut rrx) = unbounded_channel();
    let saved = receive(
        receiving_node.endpoint(),
        &transfer_key,
        &dest,
        |m| async move { m.files.len() == 2 },
        rtx,
    )
    .await
    .unwrap()
    .unwrap();
    sending.await.unwrap().unwrap();

    assert_eq!(saved, dest.join("Trip"));
    assert_eq!(std::fs::read(saved.join("day 1/big.bin")).unwrap(), big);
    assert_eq!(
        std::fs::read_to_string(saved.join("notes.txt")).unwrap(),
        "hello"
    );
    assert!(!saved.join(&part).exists());

    // The big file resumed: the first progress for it starts past the half already here.
    let mut first_offset = None;
    let mut code = None;
    while let Ok(e) = rrx.try_recv() {
        match e {
            ReceiveEvent::Progress { index: 0, offset } if first_offset.is_none() => {
                first_offset = Some(offset)
            }
            ReceiveEvent::Code { code: c } => code = Some(c),
            _ => {}
        }
    }
    assert!(first_offset.unwrap() > 1_500_000);
    // Both sides showed the same code.
    let mut sender_code = None;
    while let Ok(e) = srx.try_recv() {
        if let SendEvent::Confirm { code } = e {
            sender_code = Some(code);
        }
    }
    assert_eq!(code, sender_code);
}

#[tokio::test]
async fn refuses_a_wrong_transfer_key_and_an_unconfirmed_recipient() {
    let dir = tempfile::tempdir().unwrap();
    let trip = folder(dir.path());
    let dest = dir.path().join("inbox");
    std::fs::create_dir_all(&dest).unwrap();

    let (sending_node, _) = node().await;
    let (receiving_node, _) = node().await;
    let sender = Sender::prepare(&sending_node, &trip, &[]).await.unwrap();
    let transfer_key = sender.transfer_key().clone();
    let (stx, _srx) = unbounded_channel();
    let sending = tokio::spawn(sender.run(|_code| async { false }, stx));

    let mut forged = transfer_key.clone();
    forged.token = [0; 16];
    let (rtx, _) = unbounded_channel();
    let err = receive(
        receiving_node.endpoint(),
        &forged,
        &dest,
        |_| async { true },
        rtx,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:#}").contains("not valid"), "{err:#}");

    let (rtx, _) = unbounded_channel();
    let err = receive(
        receiving_node.endpoint(),
        &transfer_key,
        &dest,
        |_| async { true },
        rtx,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:#}").contains("did not confirm"), "{err:#}");
    assert!(
        std::fs::read_dir(&dest).unwrap().next().is_none(),
        "nothing may arrive unconfirmed"
    );
    sending.abort();
}

/// Someone holding a leaked transfer key cannot pick, in advance, a key of its own that shows the sender the
/// code the real recipient shows: the same key against the same transfer key gets a different code each time,
/// so nothing worked out before connecting holds.
#[tokio::test]
async fn the_code_cannot_be_worked_out_before_connecting() {
    let dir = tempfile::tempdir().unwrap();
    let trip = folder(dir.path());
    let dest = dir.path().join("inbox");
    std::fs::create_dir_all(&dest).unwrap();

    let (sending_node, _) = node().await;
    let (receiving_node, _) = node().await;
    let sender = Sender::prepare(&sending_node, &trip, &[]).await.unwrap();
    let transfer_key = sender.transfer_key().clone();
    let (stx, _srx) = unbounded_channel();
    let sending = tokio::spawn(sender.run(|_code| async { false }, stx));

    let mut codes = Vec::new();
    for _ in 0..2 {
        let (rtx, mut rrx) = unbounded_channel();
        let _ = receive(
            receiving_node.endpoint(),
            &transfer_key,
            &dest,
            |_| async { true },
            rtx,
        )
        .await;
        while let Ok(e) = rrx.try_recv() {
            if let ReceiveEvent::Code { code } = e {
                codes.push(code);
            }
        }
    }
    assert_eq!(codes.len(), 2, "each connection was shown a code");
    assert_ne!(codes[0], codes[1]);
    sending.abort();
}

/// A file received beside another of the same name is saved as "name (2)", and that is the path given back
/// (for Show in Finder and the command line), not the older file's.
#[tokio::test]
async fn gives_back_where_the_file_was_saved() {
    let dir = tempfile::tempdir().unwrap();
    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, "new").unwrap();
    let dest = dir.path().join("inbox");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(dest.join("notes.txt"), "old").unwrap();

    let (sending_node, _) = node().await;
    let (receiving_node, _) = node().await;
    let sender = Sender::prepare(&sending_node, &notes, &[]).await.unwrap();
    let transfer_key = sender.transfer_key().clone();
    let (stx, _srx) = unbounded_channel();
    let sending = tokio::spawn(sender.run(|_code| async { true }, stx));
    let (rtx, _) = unbounded_channel();
    let saved = receive(
        receiving_node.endpoint(),
        &transfer_key,
        &dest,
        |_| async { true },
        rtx,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(saved, dest.join("notes (2).txt"));
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), "new");
    assert_eq!(
        std::fs::read_to_string(dest.join("notes.txt")).unwrap(),
        "old"
    );
    sending.await.unwrap().unwrap();
}

type Side = (Arc<Node>, UnboundedReceiver<IncomingPush>, Paired);

/// Pairs two nodes; returns each with what it learned of the other.
async fn paired() -> (Side, Side) {
    let (alex, alex_inbox) = node().await;
    let (kari, kari_inbox) = node().await;
    let inviting = Inviting::new(&alex, "Alex's Mac").unwrap();
    let invite = inviting.invite().to_string().parse().unwrap();
    let (code_tx, code_rx) = unbounded_channel();
    // The owner compares the code the other side reads out, once it shows one.
    let code_rx = Arc::new(tokio::sync::Mutex::new(code_rx));
    let waiting = tokio::spawn(inviting.run(
        move |code, name| {
            let code_rx = code_rx.clone();
            async move {
                let shown = code_rx.lock().await.recv().await;
                name == "Kari's PC" && shown == Some(code)
            }
        },
        |_| {},
    ));
    let joined = join(&kari, &invite, "Kari's PC", move |code| {
        code_tx.send(code).unwrap();
    })
    .await
    .unwrap();
    let invited = waiting.await.unwrap().unwrap();
    alex.set_contacts([invited.id]);
    kari.set_contacts([joined.id]);
    ((alex, alex_inbox, invited), (kari, kari_inbox, joined))
}

fn push_to(node: &Node) -> PushTo {
    PushTo {
        id: node.id(),
        addrs: node.addrs(),
        from_name: "Alex's Mac".into(),
    }
}

#[tokio::test]
async fn pairs_and_pushes_to_a_contact_without_a_transfer_key_or_code() {
    let ((alex, _, kari_as_seen), (kari, mut kari_inbox, alex_as_seen)) = paired().await;
    assert_eq!(kari_as_seen.id, kari.id());
    assert_eq!(kari_as_seen.name, "Kari's PC");
    assert_eq!(alex_as_seen.id, alex.id());
    assert_eq!(alex_as_seen.name, "Alex's Mac");

    let dir = tempfile::tempdir().unwrap();
    let trip = folder(dir.path());
    let dest = dir.path().join("inbox");
    std::fs::create_dir_all(&dest).unwrap();

    let sender = Sender::prepare(&alex, &trip, &[]).await.unwrap();
    let (stx, mut srx) = unbounded_channel();
    let pushing = tokio::spawn(sender.push(push_to(&kari), |_| async { false }, stx));

    let incoming = kari_inbox.recv().await.unwrap();
    assert_eq!(incoming.from, alex.id());
    assert_eq!(incoming.name, "Alex's Mac");
    assert_eq!(incoming.manifest.files.len(), 2);
    let (rtx, _) = unbounded_channel();
    let saved = incoming.accept(&dest, rtx).await.unwrap();
    assert!(pushing.await.unwrap().unwrap());
    assert_eq!(
        std::fs::read_to_string(saved.join("notes.txt")).unwrap(),
        "hello"
    );
    while let Ok(e) = srx.try_recv() {
        assert!(
            !matches!(e, SendEvent::Confirm { .. } | SendEvent::Unreachable { .. }),
            "{e:?}"
        );
    }
}

#[tokio::test]
async fn a_contact_may_decline_and_a_stranger_may_not_push() {
    let ((alex, _, _), (kari, mut kari_inbox, _)) = paired().await;
    let dir = tempfile::tempdir().unwrap();
    let trip = folder(dir.path());

    let sender = Sender::prepare(&alex, &trip, &[]).await.unwrap();
    let (stx, _) = unbounded_channel();
    let pushing = tokio::spawn(sender.push(push_to(&kari), |_| async { false }, stx));
    kari_inbox.recv().await.unwrap().decline().await;
    assert!(!pushing.await.unwrap().unwrap(), "declined");

    // A stranger (not paired) is closed on before anything is read; the sender falls back to its transfer key.
    let (stranger, _) = node().await;
    let sender = Sender::prepare(&stranger, &trip, &[]).await.unwrap();
    let (stx, mut srx) = unbounded_channel();
    let pushing = tokio::spawn(sender.push(push_to(&kari), |_| async { false }, stx));
    // The offer is written before the other side closes on it; what counts is that it never arrives.
    while !matches!(srx.recv().await.unwrap(), SendEvent::Unreachable { .. }) {}
    assert!(
        kari_inbox.try_recv().is_err(),
        "a stranger's push was let in"
    );
    pushing.abort();
}

/// A recipient that came with the transfer key, was confirmed, and then declines ends the transfer: the
/// sender is told so, and does not go on waiting for it as if the connection had dropped.
#[tokio::test]
async fn declining_what_came_with_a_transfer_key_ends_the_transfer() {
    let dir = tempfile::tempdir().unwrap();
    let trip = folder(dir.path());
    let dest = dir.path().join("inbox");
    std::fs::create_dir_all(&dest).unwrap();
    let (sending_node, _) = node().await;
    let (receiving_node, _) = node().await;
    let sender = Sender::prepare(&sending_node, &trip, &[]).await.unwrap();
    let transfer_key = sender.transfer_key().clone();
    let (stx, mut srx) = unbounded_channel();
    let sending = tokio::spawn(sender.run(|_| async { true }, stx));
    let (rtx, _) = unbounded_channel();
    let saved = receive(
        receiving_node.endpoint(),
        &transfer_key,
        &dest,
        |_| async { false },
        rtx,
    )
    .await
    .unwrap();
    assert_eq!(saved, None);
    assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0);
    let sent = tokio::time::timeout(std::time::Duration::from_secs(10), sending)
        .await
        .expect("the sender went on waiting")
        .unwrap();
    let err = sent.unwrap_err();
    assert!(format!("{err:#}").contains("declined"), "{err:#}");
    while let Ok(e) = srx.try_recv() {
        assert!(!matches!(e, SendEvent::Interrupted { .. }), "{e:?}");
    }
}

#[tokio::test]
async fn a_contact_with_a_transfer_key_needs_no_code() {
    let ((alex, _, kari_seen), (kari, _, _)) = paired().await;
    let dir = tempfile::tempdir().unwrap();
    let trip = folder(dir.path());
    let dest = dir.path().join("inbox");
    std::fs::create_dir_all(&dest).unwrap();

    let mut sender = Sender::prepare(&alex, &trip, &[]).await.unwrap();
    sender.trust([kari_seen.id]);
    let transfer_key = sender.transfer_key().clone();
    let (stx, _) = unbounded_channel();
    // The owner would refuse any code: a contact is never asked for one.
    let sending = tokio::spawn(sender.run(|_| async { false }, stx));
    let (rtx, _) = unbounded_channel();
    let saved = receive(
        kari.endpoint(),
        &transfer_key,
        &dest,
        |_| async { true },
        rtx,
    )
    .await
    .unwrap();
    assert!(saved.is_some());
    sending.await.unwrap().unwrap();
}

#[tokio::test]
async fn another_contact_with_the_transfer_key_is_asked_for_the_code() {
    let ((alex, _, _), (kari, _, _)) = paired().await;
    let dir = tempfile::tempdir().unwrap();
    let trip = folder(dir.path());
    let dest = dir.path().join("inbox");
    std::fs::create_dir_all(&dest).unwrap();

    // Sent to nobody in particular: Kari is a contact, but the files were not sent to her.
    let sender = Sender::prepare(&alex, &trip, &[]).await.unwrap();
    let transfer_key = sender.transfer_key().clone();
    let (stx, _) = unbounded_channel();
    let asked = Arc::new(AtomicBool::new(false));
    let was_asked = asked.clone();
    let sending = tokio::spawn(sender.run(
        move |_| {
            was_asked.store(true, Ordering::SeqCst);
            async { false }
        },
        stx,
    ));
    let (rtx, _) = unbounded_channel();
    let err = receive(
        kari.endpoint(),
        &transfer_key,
        &dest,
        |_| async { true },
        rtx,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:#}").contains("did not confirm"), "{err:#}");
    assert!(asked.load(Ordering::SeqCst), "the owner was not asked");
    assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0);
    sending.abort();
}

/// A symbolic link already in the destination, under a name the sender's files use, would lead them out of
/// the folder they were accepted into. Nothing is written through one.
#[cfg(unix)]
#[tokio::test]
async fn never_writes_through_a_link_in_the_destination() {
    use std::os::unix::fs::symlink;

    let part = format!(
        "Trip/notes.txt.{}.quicfiles-part",
        &blake3::hash(b"hello").to_hex()[..8]
    );
    // The folder itself, a folder inside it, and the partly received file, each as a link.
    for link in ["Trip", "Trip/day 1", part.as_str()] {
        let dir = tempfile::tempdir().unwrap();
        let trip = folder(dir.path());
        let dest = dir.path().join("inbox");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let at = dest.join(link);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        let aim = if link.ends_with("part") {
            outside.join("victim")
        } else {
            outside.clone()
        };
        symlink(&aim, &at).unwrap();

        let (sending_node, _) = node().await;
        let (receiving_node, _) = node().await;
        let sender = Sender::prepare(&sending_node, &trip, &[]).await.unwrap();
        let transfer_key: TransferKey = sender.transfer_key().to_string().parse().unwrap();
        let (stx, _srx) = unbounded_channel();
        let sending = tokio::spawn(sender.run(|_code| async { true }, stx));
        let (rtx, _rrx) = unbounded_channel();
        let received = receive(
            receiving_node.endpoint(),
            &transfer_key,
            &dest,
            |_| async { true },
            rtx,
        )
        .await;
        sending.abort();

        let escaped: Vec<_> = std::fs::read_dir(&outside)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(escaped.is_empty(), "{link}: written outside: {escaped:?}");
        let error = format!("{:#}", received.expect_err(link));
        assert!(error.contains("symbolic link"), "{link}: {error}");
    }
}

/// An invite withdrawn (its owner closed the window, say) lets nobody pair with it, though its secret
/// and address are known.
#[tokio::test]
async fn a_withdrawn_invite_pairs_nobody() {
    let (alex, _) = node().await;
    let (kari, _) = node().await;
    let inviting = Inviting::new(&alex, "Alex's Mac").unwrap();
    let invite = inviting.invite().to_string().parse().unwrap();
    drop(inviting);
    let err = join(&kari, &invite, "Kari's PC", |_| {}).await.unwrap_err();
    assert!(err.to_string().contains("not valid any more"), "{err}");
}

/// A machine whose code the owner does not confirm is told so and not paired, and the invite still waits
/// for the right one: someone who sees an invite cannot use it up by trying it first.
#[tokio::test]
async fn an_unconfirmed_joiner_is_refused_and_the_invite_still_works() {
    let (alex, _) = node().await;
    let (mallory, _) = node().await;
    let (kari, _) = node().await;
    let inviting = Inviting::new(&alex, "Alex's Mac").unwrap();
    let invite: quicfiles_secure::Invite = inviting.invite().to_string().parse().unwrap();
    let (told_tx, mut told) = unbounded_channel();
    let waiting = tokio::spawn(inviting.run(
        |_code, name| async move { name == "Kari's PC" },
        move |why| told_tx.send(why).unwrap(),
    ));

    let err = join(&mallory, &invite, "Mallory's PC", |_| {})
        .await
        .unwrap_err();
    assert!(err.to_string().contains("did not confirm"), "{err}");
    // The owner's side hears of it too, to show the invite again.
    let why = told.recv().await.unwrap();
    assert!(why.contains("Mallory's PC"), "{why}");
    let joined = join(&kari, &invite, "Kari's PC", |_| {}).await.unwrap();
    let invited = waiting.await.unwrap().unwrap();
    assert_eq!((joined.id, joined.name.as_str()), (alex.id(), "Alex's Mac"));
    assert_eq!(
        (invited.id, invited.name.as_str()),
        (kari.id(), "Kari's PC")
    );
}

/// A file changed after it was chosen is never sent as it is now, and trying again cannot bring it: the
/// sender stops and says why, the recipient is told why, and a push does not fall back to a transfer key
/// that could not work either.
#[tokio::test]
async fn a_file_changed_since_it_was_chosen_ends_the_transfer() {
    let dir = tempfile::tempdir().unwrap();
    let trip = folder(dir.path());
    let dest = dir.path().join("inbox");
    std::fs::create_dir_all(&dest).unwrap();

    // With a transfer key.
    let (sending_node, _) = node().await;
    let (receiving_node, _) = node().await;
    let sender = Sender::prepare(&sending_node, &trip, &[]).await.unwrap();
    let transfer_key = sender.transfer_key().clone();
    std::fs::write(trip.join("notes.txt"), "hello, edited").unwrap();
    let (stx, _srx) = unbounded_channel();
    let sending = tokio::spawn(sender.run(|_| async { true }, stx));
    let (rtx, _) = unbounded_channel();
    let err = receive(
        receiving_node.endpoint(),
        &transfer_key,
        &dest,
        |_| async { true },
        rtx,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:#}").contains("notes.txt changed"), "{err:#}");
    let sent = tokio::time::timeout(std::time::Duration::from_secs(10), sending)
        .await
        .expect("the sender went on waiting")
        .unwrap();
    let err = sent.unwrap_err();
    assert!(format!("{err:#}").contains("notes.txt changed"), "{err:#}");

    // Pushed to a contact.
    let ((alex, _, _), (kari, mut kari_inbox, _)) = paired().await;
    let sender = Sender::prepare(&alex, &trip, &[]).await.unwrap();
    std::fs::write(trip.join("notes.txt"), "hello, edited again").unwrap();
    let (stx, mut srx) = unbounded_channel();
    let pushing = tokio::spawn(sender.push(push_to(&kari), |_| async { true }, stx));
    let (rtx, _) = unbounded_channel();
    let err = kari_inbox
        .recv()
        .await
        .unwrap()
        .accept(&dest, rtx)
        .await
        .unwrap_err();
    assert!(format!("{err:#}").contains("notes.txt changed"), "{err:#}");
    let pushed = tokio::time::timeout(std::time::Duration::from_secs(10), pushing)
        .await
        .expect("the sender went on waiting")
        .unwrap();
    let err = pushed.unwrap_err();
    assert!(format!("{err:#}").contains("notes.txt changed"), "{err:#}");
    while let Ok(e) = srx.try_recv() {
        assert!(!matches!(e, SendEvent::Unreachable { .. }), "{e:?}");
    }
}

/// A folder on a file's way replaced by a file is a change too: the transfer ends and says so, rather
/// than leave the recipient trying again in vain.
#[tokio::test]
async fn a_folder_replaced_by_a_file_ends_the_transfer() {
    let dir = tempfile::tempdir().unwrap();
    let trip = folder(dir.path());
    let dest = dir.path().join("inbox");
    std::fs::create_dir_all(&dest).unwrap();
    let (sending_node, _) = node().await;
    let (receiving_node, _) = node().await;
    let sender = Sender::prepare(&sending_node, &trip, &[]).await.unwrap();
    let transfer_key = sender.transfer_key().clone();
    std::fs::remove_dir_all(trip.join("day 1")).unwrap();
    std::fs::write(trip.join("day 1"), "not a folder").unwrap();
    let (stx, _srx) = unbounded_channel();
    let sending = tokio::spawn(sender.run(|_| async { true }, stx));
    let (rtx, _) = unbounded_channel();
    let err = receive(
        receiving_node.endpoint(),
        &transfer_key,
        &dest,
        |_| async { true },
        rtx,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:#}").contains("big.bin changed"), "{err:#}");
    let sent = tokio::time::timeout(std::time::Duration::from_secs(10), sending)
        .await
        .expect("the sender went on waiting")
        .unwrap();
    let err = sent.unwrap_err();
    assert!(format!("{err:#}").contains("big.bin changed"), "{err:#}");
}

/// A joiner the owner confirmed but who left before the welcome reached it is not paired; the owner's side
/// is told, and the invite waits for it to join again.
#[tokio::test]
async fn a_joiner_gone_before_the_welcome_leaves_the_invite_waiting() {
    let (alex, _) = node().await;
    let (kari, _) = node().await;
    let inviting = Inviting::new(&alex, "Alex's Mac").unwrap();
    let invite: quicfiles_secure::Invite = inviting.invite().to_string().parse().unwrap();
    let gone = Arc::new(tokio::sync::Notify::new());
    let first = Arc::new(AtomicBool::new(true));
    let (told_tx, mut told) = unbounded_channel();
    let waiting = {
        let gone = gone.clone();
        tokio::spawn(inviting.run(
            move |_code, _name| {
                let (gone, first) = (gone.clone(), first.swap(false, Ordering::SeqCst));
                async move {
                    // The first time, the owner confirms only once the joiner has left.
                    if first {
                        gone.notified().await;
                        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                    }
                    true
                }
            },
            move |why| told_tx.send(why).unwrap(),
        ))
    };
    let (code_tx, code_rx) = tokio::sync::oneshot::channel();
    let first_try = {
        let (kari, invite) = (kari.clone(), invite.clone());
        tokio::spawn(async move {
            join(&kari, &invite, "Kari's PC", move |code| {
                let _ = code_tx.send(code);
            })
            .await
        })
    };
    code_rx.await.unwrap();
    first_try.abort();
    let _ = first_try.await;
    gone.notify_one();
    let why = told.recv().await.unwrap();
    assert!(why.contains("Kari's PC left"), "{why}");

    let joined = join(&kari, &invite, "Kari's PC", |_| {}).await.unwrap();
    let invited = waiting.await.unwrap().unwrap();
    assert_eq!(joined.id, alex.id());
    assert_eq!(invited.id, kari.id());
}
