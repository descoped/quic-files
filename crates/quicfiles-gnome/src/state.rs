//! What the service has said, as the window shows it: the lists, the rows drawn from them, and what each
//! event asks of the window (a notice, a page to show, a notification). No GTK here, so it is tested on
//! any system. The words are the Windows app's (`quicfiles-app`), and the Mac app's for notifications.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
};

use quicfiles_core::api::{
    ContactInfo, Direction, Event, PairingInfo, PairingRole, PairingState, ShareInfo, TransferInfo,
    TransferState,
};

use quicfiles_core::follow::{COPY_PENDING, LinkNews, Links, Questions};

use crate::{
    activity::{self, Log},
    format,
    history::{EndedShare, EndedTransfer, History, Kept, LIMIT, Reason},
};

/// The pages in the sidebar, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Send,
    Receive,
    Transfers,
    Contacts,
    Links,
}

impl Page {
    pub const ALL: [Page; 5] = [
        Page::Send,
        Page::Receive,
        Page::Transfers,
        Page::Contacts,
        Page::Links,
    ];

    /// The page's name in the stack and in actions.
    pub fn id(self) -> &'static str {
        match self {
            Page::Send => "send",
            Page::Receive => "receive",
            Page::Transfers => "transfers",
            Page::Contacts => "contacts",
            Page::Links => "links",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::Send => "Send",
            Page::Receive => "Receive",
            Page::Transfers => "Transfers",
            Page::Contacts => "Contacts",
            Page::Links => "Links",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Page::Send => "document-send-symbolic",
            Page::Receive => "folder-download-symbolic",
            Page::Transfers => "network-transmit-receive-symbolic",
            Page::Contacts => "system-users-symbolic",
            Page::Links => "insert-link-symbolic",
        }
    }

    pub fn from_id(id: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|p| p.id() == id)
    }
}

/// How the Send page sends: three ways, kept apart and named for what they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendKind {
    /// Straight to another QuicFiles, end to end encrypted, nobody in between.
    Direct,
    /// A download link through Cloudflare, for anyone with a browser.
    Link,
    /// Over HTTPS on this network, for a device with only curl.
    Network,
}

impl SendKind {
    pub fn title(self) -> &'static str {
        match self {
            SendKind::Direct => "Directly to QuicFiles",
            SendKind::Link => "As a Download Link",
            SendKind::Network => "With curl",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            SendKind::Direct => DIRECT,
            SendKind::Link => SEALED_LINK,
            SendKind::Network => NETWORK_LINK,
        }
    }

    /// Whether nothing passes through a server: shown green, else blue (information).
    pub fn private(self) -> bool {
        self != SendKind::Link
    }

    pub fn about(self) -> &'static str {
        match self {
            SendKind::Direct => {
                "The recipient needs QuicFiles on their computer, on the same network. To a contact it \
                 goes without a transfer key or a code; to anyone else you give a one-off transfer key \
                 and compare a code."
            }
            SendKind::Link => {
                "For someone without QuicFiles: they download in a browser. Use Direct for anything \
                 confidential."
            }
            SendKind::Network => {
                "For a device on this network with only curl, such as a router or a NAS: copy the curl \
                 command in Links and paste it into its terminal. Run again, it resumes."
            }
        }
    }

    pub fn button(self) -> &'static str {
        match self {
            SendKind::Direct => "Send Directly",
            SendKind::Link => "Make Link",
            SendKind::Network => "Make curl Command",
        }
    }
}

pub const DIRECT: &str = "Direct and end-to-end encrypted. Nothing passes through a server.";
pub const SEALED_LINK: &str = "Link through Cloudflare, end-to-end encrypted: Cloudflare carries the file but \
     cannot read it. It sees your IP address and the recipient's, and anyone with the whole link can open it.";
pub const PLAIN_LINK: &str = "Plain link through Cloudflare, not encrypted end to end: Cloudflare can read the \
     file. It sees your IP address and the recipient's, and anyone with the link can open it.";
pub const LOCAL_LINK: &str = "Only on this computer, for testing (quicfiles send --local): no tunnel, nothing \
     leaves it.";
pub const NETWORK_LINK: &str = "On this network only, over HTTPS pinned to this link's key. Nothing passes \
     through a server, and no port is opened in the router.";
pub const NOT_REACHABLE: &str = "Only computers on this network can connect: QuicFiles opens no port in the \
     router. For someone elsewhere, share a sealed link instead.";

/// The link lengths offered on the Send page, and what each is in seconds.
pub const EXPIRIES: [(&str, u64); 3] =
    [("1 hour", 3600), ("1 day", 86_400), ("7 days", 7 * 86_400)];

/// The first choice under "To" on the Send page; contacts follow it.
pub const ONE_OFF: &str = "A one-off transfer key (with a code)";

/// What an event asks of the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// A short line for a while (a toast).
    Notice(String),
    /// Something waits for the owner on this page.
    Show(Page),
    /// A desktop notification, sent only when the window is not in front. `id` replaces an earlier one
    /// about the same thing.
    Notify {
        id: String,
        title: String,
        body: String,
    },
    /// Ask the service again whether it can be reached from the internet.
    RefreshReach,
}

/// What the service has said.
#[derive(Default)]
pub struct Data {
    pub transfers: BTreeMap<String, TransferInfo>,
    pub speeds: HashMap<String, u64>,
    pub contacts: Vec<ContactInfo>,
    pub pairings: BTreeMap<String, PairingInfo>,
    pub links: Links,
    /// What happened to each link and transfer.
    pub activity: Log,
    /// The links that ended, newest first.
    pub ended: Vec<EndedShare>,
    history: History,
    questions: Questions,
}

impl Data {
    /// What `history` kept, before the service is connected.
    pub fn with_history(history: History) -> Data {
        let kept = history.load();
        let mut data = Data {
            ended: kept.shares,
            history,
            ..Data::default()
        };
        for EndedTransfer { transfer, activity } in kept.transfers {
            data.activity.put(&transfer.id, activity);
            data.transfers.insert(transfer.id.clone(), transfer);
        }
        data
    }

    /// Keeps the ended links and the finished transfers for the next launch.
    fn save_history(&self) {
        self.history.save(&Kept {
            shares: self.ended.clone(),
            transfers: self
                .newest_transfers()
                .into_iter()
                .filter(|t| t.state.is_finished())
                .take(LIMIT)
                .map(|t| EndedTransfer::new(t, self.activity.of(&t.id)))
                .collect(),
        });
    }

    /// A link ended: it goes to the history, with what happened to it.
    fn share_ended(&mut self, id: &str, reason: Reason) {
        let Some(share) = self.links.shares.get(id) else {
            return;
        };
        self.activity.note(
            id,
            "process-stop-symbolic",
            format!("Sharing ended. {}", reason.sentence()),
        );
        let ended = EndedShare::new(share, reason, format::now(), self.activity.take(id));
        self.ended.retain(|e| e.id != id);
        self.ended.insert(0, ended);
        self.ended.truncate(LIMIT);
    }

    /// Takes what the service has, when it is (again) connected.
    pub fn load(
        &mut self,
        shares: Vec<ShareInfo>,
        transfers: Vec<TransferInfo>,
        contacts: Vec<ContactInfo>,
        pairings: Vec<PairingInfo>,
    ) {
        // What was under way here and the service no longer has, it lost when it stopped.
        let running: HashSet<&str> = transfers.iter().map(|t| t.id.as_str()).collect();
        let mut over = false;
        for t in self.transfers.values_mut() {
            if !t.state.is_finished() && !running.contains(t.id.as_str()) {
                t.state = TransferState::Failed;
                t.message = Some("The sharing service stopped before it finished.".into());
                self.activity.transfer(t);
                over = true;
            }
        }
        for t in transfers {
            over |= self.keep_transfer(t);
        }
        // The links it no longer has ended without a word.
        let gone: Vec<String> = self
            .links
            .shares
            .keys()
            .filter(|id| !shares.iter().any(|s| s.id == **id))
            .cloned()
            .collect();
        for id in &gone {
            self.share_ended(id, Reason::ServiceStopped);
        }
        if over || !gone.is_empty() {
            self.save_history();
        }
        for share in &shares {
            self.activity.started(share);
        }
        self.links.load(shares);
        // Each comes again with the transfer's next progress.
        self.speeds.clear();
        self.contacts = contacts;
        self.pairings = pairings.into_iter().map(|p| (p.id.clone(), p)).collect();
    }

    /// Whether closing the window must leave the service running: links run, files are on their way or
    /// an invite waits.
    pub fn busy(&self) -> bool {
        !self.links.shares.is_empty()
            || self.transfers.values().any(|t| !t.state.is_finished())
            || self.pairings.values().any(|p| !p.state.is_finished())
    }

    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        let mut effects = Vec::new();
        match event {
            Event::TransferUpdated { transfer } => self.transfer_updated(transfer, &mut effects),
            Event::TransferProgress {
                id,
                done,
                total,
                bytes_per_sec,
            } => {
                if let Some(t) = self.transfers.get_mut(&id) {
                    t.done = done;
                    t.total = total;
                    self.speeds.insert(id, bytes_per_sec);
                }
            }
            Event::PairingUpdated { pairing } => self.pairing_updated(pairing, &mut effects),
            Event::ContactsChanged { contacts } => {
                self.contacts = contacts;
                effects.push(Effect::RefreshReach);
            }
            // The rest is about links.
            event => {
                // A download going on after a pause was told when it started.
                let resumed = matches!(
                    event,
                    Event::DownloadStarted {
                        resumed_at_percent: Some(_),
                        ..
                    }
                );
                let before = self.links.shares.get(event.share_id());
                self.activity.link_event(&event, before);
                if let Event::ShareEnded { id, reason } = &event {
                    self.share_ended(id, (*reason).into());
                    self.save_history();
                }
                if let Some(news) = self.links.apply(event) {
                    effects.extend(news.notice().map(Effect::Notice));
                    if !resumed {
                        effects.extend(link_notification(&news));
                    }
                }
            }
        }
        effects
    }

    /// An invite changed: asks the owner to compare the code, or tells how it ended.
    fn pairing_updated(&mut self, pairing: PairingInfo, effects: &mut Vec<Effect>) {
        let asking = pairing.state == PairingState::ConfirmCode;
        let code = pairing.code.as_deref();
        if self.questions.ask(&pairing.id, asking, pairing.state, code) {
            effects.push(Effect::Show(Page::Contacts));
            effects.push(Effect::Notify {
                id: format!("pairing-{}", pairing.id),
                title: "Check the code".into(),
                body: format!(
                    "{} wants to become a contact. Compare the code.",
                    pairing.peer.as_deref().unwrap_or("Someone")
                ),
            });
        }
        if !pairing.state.is_finished() {
            self.pairings.insert(pairing.id.clone(), pairing);
            return;
        }
        self.pairings.remove(&pairing.id);
        if pairing.state != PairingState::Cancelled {
            effects.extend(pairing.message.map(Effect::Notice));
        }
    }

    /// A transfer changed: shown, and told to the owner when it asks something of them or reaches an end.
    fn transfer_updated(&mut self, transfer: TransferInfo, effects: &mut Vec<Effect>) {
        let before = self.transfers.get(&transfer.id).map(|t| t.state);
        // The first transfer opens the service's node: whether it can be reached is known now.
        if before.is_none() {
            effects.push(Effect::RefreshReach);
        }
        let asks = matches!(
            transfer.state,
            TransferState::ConfirmCode | TransferState::Offered
        );
        if self
            .questions
            .ask(&transfer.id, asks, transfer.state, transfer.code.as_deref())
        {
            effects.push(Effect::Show(Page::Transfers));
            effects.extend(transfer_notification(&transfer));
        } else if !asks && before != Some(transfer.state) {
            effects.extend(transfer_notification(&transfer));
        }
        if transfer.state.is_finished() {
            self.speeds.remove(&transfer.id);
        }
        if self.keep_transfer(transfer) {
            self.save_history();
        }
    }

    /// Takes a transfer as it is now and notes what changed. True when it finished now, for the history.
    fn keep_transfer(&mut self, t: TransferInfo) -> bool {
        let same = self
            .transfers
            .get(&t.id)
            .is_some_and(|before| before.state == t.state && before.message == t.message);
        if !same {
            self.activity.transfer(&t);
        }
        let finished = !same && t.state.is_finished();
        self.transfers.insert(t.id.clone(), t);
        finished
    }

    /// Forgets one finished transfer.
    pub fn forget(&mut self, id: &str) {
        self.transfers.remove(id);
        self.activity.take(id);
        self.save_history();
    }

    pub fn clear_finished(&mut self) {
        let finished = self.transfers.extract_if(.., |_, t| t.state.is_finished());
        for (id, _) in finished {
            self.activity.take(&id);
        }
        self.save_history();
    }

    /// Forgets one link that ended.
    pub fn forget_ended(&mut self, id: &str) {
        self.ended.retain(|e| e.id != id);
        self.save_history();
    }

    pub fn clear_ended(&mut self) {
        self.ended.clear();
        self.save_history();
    }

    pub fn ended_rows(&self) -> Vec<EndedRow> {
        self.ended.iter().map(EndedRow::new).collect()
    }

    fn newest_transfers(&self) -> Vec<&TransferInfo> {
        let mut transfers: Vec<&TransferInfo> = self.transfers.values().collect();
        transfers.sort_by_key(|t| std::cmp::Reverse(t.created_at));
        transfers
    }

    /// Newest first.
    pub fn transfer_rows(&self) -> Vec<TransferRow> {
        self.newest_transfers()
            .into_iter()
            .map(|t| {
                let mut row = TransferRow::new(t, self.speeds.get(&t.id).copied().unwrap_or(0));
                row.activity = self.activity.of(&t.id).to_vec();
                row
            })
            .collect()
    }

    /// Transfers waiting for the owner's answer.
    pub fn transfers_asking(&self) -> usize {
        self.transfers
            .values()
            .filter(|t| matches!(t.state, TransferState::ConfirmCode | TransferState::Offered))
            .count()
    }

    /// Oldest first, as in the Mac app.
    pub fn pairing_rows(&self) -> Vec<PairingRow> {
        let mut pairings: Vec<&PairingInfo> = self.pairings.values().collect();
        pairings.sort_by_key(|p| p.created_at);
        pairings.into_iter().map(PairingRow::new).collect()
    }

    pub fn pairings_asking(&self) -> usize {
        self.pairings
            .values()
            .filter(|p| p.state == PairingState::ConfirmCode)
            .count()
    }

    pub fn contact_rows(&self) -> Vec<ContactRow> {
        self.contacts
            .iter()
            .map(|c| ContactRow {
                id: c.id.clone(),
                name: c.name.clone(),
                seen: format::seen(c.last_seen),
            })
            .collect()
    }

    /// Who the Send page can send to: a one-off transfer key, then each contact (with its id).
    pub fn recipients(&self) -> Vec<(String, Option<String>)> {
        std::iter::once((ONE_OFF.to_owned(), None))
            .chain(
                self.contacts
                    .iter()
                    .map(|c| (c.name.clone(), Some(c.id.clone()))),
            )
            .collect()
    }

    /// Newest first, as in the Mac app.
    pub fn link_rows(&self) -> Vec<LinkRow> {
        let mut shares: Vec<&ShareInfo> = self.links.shares.values().collect();
        shares.sort_by_key(|s| std::cmp::Reverse(s.created_at));
        shares
            .into_iter()
            .map(|s| {
                let mut row = LinkRow::new(s);
                row.activity = self.activity.of(&s.id).to_vec();
                if let Some(d) = self.links.download(&s.id) {
                    row.fraction = d.fraction();
                    row.progress = format!(
                        "{}% · {} of {} · {}/s",
                        (row.fraction * 100.0) as u32,
                        format::bytes(d.sent),
                        format::bytes(d.len),
                        format::bytes(d.bytes_per_sec)
                    );
                }
                row
            })
            .collect()
    }
}

/// What the Mac app says when a link's download starts or completes, or the link ends.
fn link_notification(news: &LinkNews) -> Option<Effect> {
    let (id, title, body) = match news {
        LinkNews::DownloadStarted { id, name, from } => (
            id,
            "Download started",
            format!("{name} is downloading from {from}."),
        ),
        LinkNews::DownloadCompleted {
            id,
            name,
            completed,
            max_downloads,
        } => (
            id,
            "Download complete",
            format!("{name} arrived ({completed} of {max_downloads})."),
        ),
        LinkNews::Ended { id, name, reason } => (
            id,
            "Sharing ended",
            format!("The link for {name} ended because {}.", reason.describe()),
        ),
        // The window says both.
        LinkNews::Ready { .. } | LinkNews::WrongPassphrase { .. } => return None,
    };
    Some(Effect::Notify {
        id: format!("link-{id}"),
        title: title.into(),
        body,
    })
}

/// What the Mac app says when a transfer waits for the owner, or finished.
fn transfer_notification(t: &TransferInfo) -> Option<Effect> {
    let peer = t
        .contact
        .as_deref()
        .unwrap_or(if t.direction == Direction::Send {
            "the recipient"
        } else {
            "the sender"
        });
    let title = if t.name.is_empty() {
        format!("From {peer}")
    } else {
        t.name.clone()
    };
    let (heading, body) = match t.state {
        TransferState::ConfirmCode => (
            "Check the code",
            format!("Someone connected to receive {title}. Compare the code with the recipient."),
        ),
        TransferState::Offered => (
            "Files offered",
            format!("{} offers {title}. Take it?", capital(peer)),
        ),
        TransferState::Done => (
            if t.direction == Direction::Send {
                "Sent"
            } else {
                "Received"
            },
            format!("{title}: every file matched its checksum."),
        ),
        TransferState::Failed => (
            "Transfer failed",
            format!("{title}: {}", t.message.as_deref().unwrap_or("it failed.")),
        ),
        _ => return None,
    };
    Some(Effect::Notify {
        id: format!("transfer-{}", t.id),
        title: heading.into(),
        body,
    })
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// A direct transfer, as its card shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct TransferRow {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub sending: bool,
    pub state: TransferState,
    pub code: String,
    pub transfer_key: String,
    pub show_transfer_key: bool,
    pub reachable: bool,
    pub message: String,
    pub fraction: f64,
    pub progress: String,
    pub files: String,
    pub saved: String,
    /// What happened to it, oldest first.
    pub activity: Vec<activity::Entry>,
}

impl TransferRow {
    pub fn new(t: &TransferInfo, speed: u64) -> TransferRow {
        let sending = t.direction == Direction::Send;
        let who = t.contact.as_deref().unwrap_or(if sending {
            "the recipient"
        } else {
            "the sender"
        });
        let mut detail = if sending {
            format!("To {who}")
        } else {
            format!("From {who}")
        };
        if !t.files.is_empty() {
            let n = t.files.len();
            let count = if n == 1 {
                "1 file".to_owned()
            } else {
                format!("{n} files")
            };
            detail.push_str(&format!(" · {count} · {}", format::bytes(t.total)));
        }
        let title = if t.name.is_empty() {
            "Waiting for the list of files".to_owned()
        } else {
            t.name.clone()
        };
        let mut files: Vec<String> = t
            .files
            .iter()
            .take(8)
            .map(|f| format!("{}  ({})", f.path, format::bytes(f.size)))
            .collect();
        if t.files.len() > 8 {
            files.push(format!("… and {} more", t.files.len() - 8));
        }
        if !sending {
            files.push(format!("To be saved in {}", t.path.display()));
        }
        let mut progress = format!("{} of {}", format::bytes(t.done), format::bytes(t.total));
        if speed > 0 {
            progress.push_str(&format!(" · {}/s", format::bytes(speed)));
        }
        TransferRow {
            id: t.id.clone(),
            title,
            detail,
            sending,
            state: t.state,
            code: t.code.clone().unwrap_or_default(),
            transfer_key: t.transfer_key.clone().unwrap_or_default(),
            show_transfer_key: t.show_transfer_key,
            reachable: t.reachable_from_internet,
            message: t.message.clone().unwrap_or_default(),
            fraction: if t.total == 0 {
                0.0
            } else {
                (t.done as f64 / t.total as f64).clamp(0.0, 1.0)
            },
            progress,
            files: files.join("\n"),
            saved: t
                .saved
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            activity: Vec::new(),
        }
    }

    pub fn finished(&self) -> bool {
        self.state.is_finished()
    }

    /// Whether the card shows the transfer key to give: sending, waiting, and without a contact (or the
    /// contact could not be reached).
    pub fn gives_transfer_key(&self) -> bool {
        self.sending && self.state == TransferState::Waiting && self.show_transfer_key
    }

    /// What the service says about the transfer, under the card's body: beside the transfer key too (a contact
    /// who could not be reached, a connection that dropped, a code refused), as the Mac app does. Waiting for a
    /// contact, the waiting line says it.
    pub fn note(&self) -> Option<&str> {
        let in_waiting_line = self.state == TransferState::Waiting && !self.gives_transfer_key();
        (!self.finished() && !in_waiting_line && !self.message.is_empty())
            .then_some(self.message.as_str())
    }

    /// The card's state, in a few words, for its first line.
    pub fn status(&self) -> &'static str {
        match self.state {
            TransferState::Waiting if self.gives_transfer_key() => "Waiting for the recipient",
            TransferState::Waiting => "Connecting",
            TransferState::ConfirmCode => "Check the code",
            TransferState::ShowCode => "Read the code to the sender",
            TransferState::Offered => "Offered to you",
            TransferState::Transferring if self.sending => "Sending",
            TransferState::Transferring => "Receiving",
            TransferState::Done if self.sending => "Sent",
            TransferState::Done => "Received",
            TransferState::Failed => "Failed",
            TransferState::Cancelled => "Cancelled",
        }
    }

    /// The row without what moves twice a second and what is drawn on its own, to tell whether the card's body must be drawn again.
    pub fn body_key(&self) -> TransferRow {
        TransferRow {
            fraction: 0.0,
            progress: String::new(),
            detail: String::new(),
            activity: Vec::new(),
            ..self.clone()
        }
    }
}

/// Two machines becoming contacts, as its card shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingRow {
    pub id: String,
    pub inviting: bool,
    pub state: PairingState,
    pub code: String,
    pub invite: String,
    pub peer: String,
    pub message: String,
}

impl PairingRow {
    pub fn new(p: &PairingInfo) -> PairingRow {
        PairingRow {
            id: p.id.clone(),
            inviting: p.role == PairingRole::Invite,
            state: p.state,
            code: p.code.clone().unwrap_or_default(),
            invite: p.invite.clone().unwrap_or_default(),
            peer: p.peer.clone().unwrap_or_else(|| "the other person".into()),
            message: p.message.clone().unwrap_or_default(),
        }
    }

    pub fn title(&self) -> String {
        if self.inviting {
            "Inviting a contact".into()
        } else {
            format!("Joining {}", self.peer)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactRow {
    pub id: String,
    pub name: String,
    pub seen: String,
}

/// What kind of link a share is, which says who can read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    /// For curl on this network, pinned to the link's key.
    Network,
    /// Served on this computer only, with no tunnel: a test link from the command line.
    Local,
    /// Through Cloudflare, end to end encrypted.
    Sealed,
    /// Through Cloudflare, which can read it.
    Plain,
}

impl LinkKind {
    pub fn badge(self) -> &'static str {
        match self {
            LinkKind::Network => NETWORK_LINK,
            LinkKind::Local => LOCAL_LINK,
            LinkKind::Sealed => SEALED_LINK,
            LinkKind::Plain => PLAIN_LINK,
        }
    }

    /// Whether nothing passes through a server: shown green, else blue (information), or as a warning for a
    /// plain link.
    pub fn private(self) -> bool {
        matches!(self, LinkKind::Network | LinkKind::Local)
    }
}

/// A running link, as its card shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkRow {
    pub id: String,
    pub name: String,
    pub link: String,
    pub kind: LinkKind,
    /// A network link's curl command; empty for a link through Cloudflare.
    pub curl: String,
    /// The same for a Windows terminal: curl.exe.
    pub curl_windows: String,
    /// The file's SHA-256, for the recipient to check what arrived.
    pub sha256: String,
    pub detail: String,
    /// Who can open it.
    pub access: String,
    /// It does not open yet: Cloudflare has not published its name.
    pub pending: bool,
    /// How far the download has come, while one runs; empty when none does.
    pub fraction: f64,
    pub progress: String,
    /// What happened to it, oldest first.
    pub activity: Vec<activity::Entry>,
}

impl LinkRow {
    pub fn new(s: &ShareInfo) -> LinkRow {
        let mut detail = format!(
            "{} · {} of {} download{} · ends {}",
            format::bytes(s.len),
            s.completed,
            s.max_downloads,
            if s.max_downloads == 1 { "" } else { "s" },
            format::until(s.expires_at)
        );
        if s.active_downloads > 0 {
            detail.push_str(&format!(" · {} downloading now", s.active_downloads));
        }
        if !s.allow.is_empty() {
            detail.push_str(" · email PIN");
        }
        if s.passphrase {
            detail.push_str(" · passphrase");
        }
        let kind = if s.curl.is_some() {
            LinkKind::Network
        } else if is_loopback_link(&s.link) {
            LinkKind::Local
        } else if s.sealed {
            LinkKind::Sealed
        } else {
            LinkKind::Plain
        };
        LinkRow {
            id: s.id.clone(),
            name: s.name.clone(),
            link: s.link.clone(),
            kind,
            curl: s.curl.clone().unwrap_or_default(),
            curl_windows: s.curl_windows.clone().unwrap_or_default(),
            sha256: s.sha256.clone(),
            detail,
            access: access(s),
            pending: s.pending,
            fraction: 0.0,
            progress: String::new(),
            activity: Vec::new(),
        }
    }

    /// What to give the other side: the curl command for a network link, else the link.
    pub fn shown(&self) -> &str {
        if self.curl.is_empty() {
            &self.link
        } else {
            &self.curl
        }
    }

    pub fn copy_label(&self) -> &'static str {
        if self.pending {
            COPY_PENDING
        } else if self.curl.is_empty() {
            "Copy Link"
        } else {
            "Copy curl Command"
        }
    }
}

/// A link that ended, as the history shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndedRow {
    pub id: String,
    pub name: String,
    /// "Expired · 5 minutes ago · 2.4 MB"
    pub detail: String,
    /// When and why it ended.
    pub ended: String,
    pub downloads: String,
    pub shared: String,
    pub path: PathBuf,
    /// What happened to it, oldest first.
    pub activity: Vec<activity::Entry>,
}

impl EndedRow {
    pub fn new(e: &EndedShare) -> EndedRow {
        EndedRow {
            id: e.id.clone(),
            name: e.name.clone(),
            detail: format!(
                "{} · {} · {}",
                e.reason.short(),
                format::ago(e.at),
                format::bytes(e.len)
            ),
            ended: format!("{}. {}", format::date(e.at), e.reason.sentence()),
            downloads: format!("{} of {}", e.completed, e.max_downloads),
            shared: format::date(e.created_at),
            path: e.path.clone(),
            activity: e.activity.clone(),
        }
    }
}

/// Who can open a link, in the Mac app's words.
fn access(s: &ShareInfo) -> String {
    let named = format!("Only {}, after an emailed PIN", s.allow.join(", "));
    match (s.allow.is_empty(), s.passphrase) {
        (true, false) => "Anyone with the link".into(),
        (true, true) => "Anyone with the link and the passphrase".into(),
        (false, false) => named,
        (false, true) => format!("{named}, and the passphrase"),
    }
}

/// A link served on this computer only (`quicfiles send --local`): its host is a loopback address.
pub fn is_loopback_link(link: &str) -> bool {
    let host = link
        .split_once("://")
        .map_or(link, |(_, rest)| rest)
        .split(['/', '#'])
        .next()
        .unwrap_or_default();
    // "[::1]:8080" or "[::1]", else "127.0.0.1:8080" or "localhost".
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Email addresses from what the owner typed: separated by commas, semicolons, spaces or new
/// lines.
pub fn emails(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|e| !e.is_empty())
        .map(str::to_owned)
        .collect()
}

/// True for "name@example.com" and "*@example.com", as the service takes them (`engine::validate`).
fn is_email_like(entry: &str) -> bool {
    entry.split_once('@').is_some_and(|(name, domain)| {
        !name.is_empty()
            && !domain.contains('@')
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
    })
}

/// What is wrong with the addresses typed for the only people who may open a link.
pub fn emails_problem(text: &str) -> Option<String> {
    let emails = emails(text);
    if emails.is_empty() {
        return Some("Add at least one email address.".into());
    }
    emails
        .iter()
        .find(|e| !is_email_like(e))
        .map(|bad| format!("“{bad}” is not an email address."))
}

/// A transfer key or invite as typed or pasted: without the spaces and line breaks a chat adds.
pub fn compact(text: &str) -> String {
    text.split_whitespace().collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use quicfiles_core::api::{EndReason, TransferFile};

    use super::*;

    pub fn transfer(id: &str, direction: Direction, state: TransferState) -> TransferInfo {
        TransferInfo {
            id: id.into(),
            direction,
            name: "holiday.zip".into(),
            path: PathBuf::from("/home/example/Downloads"),
            transfer_key: Some("qf1-example".into()),
            reachable_from_internet: false,
            state,
            code: Some("123456".into()),
            files: vec![TransferFile {
                path: "holiday.zip".into(),
                size: 3_100_000,
            }],
            total: 3_100_000,
            done: 1_000_000,
            message: None,
            saved: None,
            contact: None,
            show_transfer_key: direction == Direction::Send,
            created_at: 100,
        }
    }

    pub fn share(id: &str) -> ShareInfo {
        ShareInfo {
            id: id.into(),
            name: "report.pdf".into(),
            path: PathBuf::from("/home/example/report.pdf"),
            len: 2_400_000,
            zipped_files: None,
            sha256: "ab".repeat(32),
            link: format!("https://word-word.example.com/{id}#key"),
            created_at: 0,
            expires_at: u64::MAX / 2,
            max_downloads: 3,
            completed: 1,
            allow: Vec::new(),
            passphrase: false,
            active_downloads: 0,
            sealed: true,
            curl: None,
            curl_windows: None,
            pending: false,
        }
    }

    fn pairing(id: &str, role: PairingRole, state: PairingState) -> PairingInfo {
        PairingInfo {
            id: id.into(),
            role,
            state,
            code: Some("654321".into()),
            invite: Some("qf1p-example".into()),
            peer: Some("Laptop".into()),
            message: None,
            created_at: 0,
        }
    }

    #[test]
    fn a_local_test_link_is_told_apart() {
        assert!(is_loopback_link("http://127.0.0.1:40371/abc#key"));
        assert!(is_loopback_link("http://localhost:8080/abc"));
        assert!(is_loopback_link("http://[::1]/abc"));
        assert!(is_loopback_link("http://[::1]:8080/abc#key"));
        assert!(!is_loopback_link("https://word-word.example.com/abc#key"));
        assert!(!is_loopback_link("https://203.0.113.20:5000/abc"));
    }

    #[test]
    fn a_link_card_says_what_kind_it_is() {
        let mut s = share("a1");
        assert_eq!(LinkRow::new(&s).kind, LinkKind::Sealed);
        assert!(!LinkKind::Sealed.private());
        s.sealed = false;
        assert_eq!(LinkRow::new(&s).kind, LinkKind::Plain);
        s.link = "http://127.0.0.1:40371/a1".into();
        assert_eq!(LinkRow::new(&s).kind, LinkKind::Local);
        s.curl = Some("curl --pinnedpubkey sha256//x https://203.0.113.5:4433/a1".into());
        let row = LinkRow::new(&s);
        assert_eq!(row.kind, LinkKind::Network);
        assert_eq!(row.shown(), s.curl.as_deref().unwrap());
        assert_eq!(row.copy_label(), "Copy curl Command");
    }

    #[test]
    fn a_link_row_reads_well() {
        let mut s = share("a1");
        s.active_downloads = 2;
        s.passphrase = true;
        let row = LinkRow::new(&s);
        assert!(
            row.detail
                .starts_with("2.4 MB · 1 of 3 downloads · ends in "),
            "{}",
            row.detail
        );
        assert!(row.detail.ends_with(" · 2 downloading now · passphrase"));
        assert_eq!(row.copy_label(), "Copy Link");
        s.max_downloads = 1;
        assert!(LinkRow::new(&s).detail.contains("1 of 1 download ·"));
    }

    #[test]
    fn a_link_says_who_can_open_it() {
        let mut s = share("a1");
        assert_eq!(LinkRow::new(&s).access, "Anyone with the link");
        s.passphrase = true;
        assert_eq!(
            LinkRow::new(&s).access,
            "Anyone with the link and the passphrase"
        );
        s.allow = vec!["name@example.com".into(), "*@example.org".into()];
        let row = LinkRow::new(&s);
        assert_eq!(
            row.access,
            "Only name@example.com, *@example.org, after an emailed PIN, and the passphrase"
        );
        assert!(row.detail.ends_with(" · email PIN · passphrase"));
        s.passphrase = false;
        assert!(LinkRow::new(&s).access.ends_with(", after an emailed PIN"));
    }

    #[test]
    fn addresses_are_read_as_they_are_typed() {
        assert_eq!(
            emails(" name@example.com, *@example.org;\tb@example.com\n"),
            ["name@example.com", "*@example.org", "b@example.com"]
        );
        assert_eq!(emails_problem("name@example.com *@example.org"), None);
        assert_eq!(
            emails_problem(" , ").as_deref(),
            Some("Add at least one email address.")
        );
        for bad in [
            "@",
            "alice@",
            "@example.com",
            "a@b@example.com",
            "a@example",
            "a@.example.com",
            "a@example.com.",
            "example.com",
        ] {
            assert_eq!(
                emails_problem(&format!("name@example.com, {bad}")),
                Some(format!("“{bad}” is not an email address."))
            );
        }
    }

    #[test]
    fn a_transfer_row_reads_well() {
        let mut t = transfer("d1", Direction::Send, TransferState::Transferring);
        let row = TransferRow::new(&t, 2_000_000);
        assert_eq!(row.title, "holiday.zip");
        assert_eq!(row.detail, "To the recipient · 1 file · 3.1 MB");
        assert_eq!(row.progress, "1.0 MB of 3.1 MB · 2.0 MB/s");
        assert!((row.fraction - 1.0 / 3.1).abs() < 1e-9);
        assert_eq!(row.status(), "Sending");
        assert_eq!(row.files, "holiday.zip  (3.1 MB)");

        t.direction = Direction::Receive;
        t.contact = Some("Laptop".into());
        t.name.clear();
        t.files.clear();
        t.state = TransferState::ShowCode;
        let row = TransferRow::new(&t, 0);
        assert_eq!(row.title, "Waiting for the list of files");
        assert_eq!(row.detail, "From Laptop");
        assert_eq!(row.progress, "1.0 MB of 3.1 MB");
        assert_eq!(row.files, "To be saved in /home/example/Downloads");
        assert_eq!(row.status(), "Read the code to the sender");
    }

    #[test]
    fn many_files_are_cut_short() {
        let mut t = transfer("d1", Direction::Send, TransferState::Offered);
        t.files = (0..10)
            .map(|i| TransferFile {
                path: format!("f{i}"),
                size: 1,
            })
            .collect();
        let row = TransferRow::new(&t, 0);
        assert_eq!(row.files.lines().count(), 9);
        assert_eq!(row.files.lines().last(), Some("… and 2 more"));
        assert_eq!(row.detail, "To the recipient · 10 files · 3.1 MB");
    }

    #[test]
    fn the_transfer_key_shows_only_while_waiting_to_send() {
        let t = transfer("d1", Direction::Send, TransferState::Waiting);
        assert!(TransferRow::new(&t, 0).gives_transfer_key());
        assert_eq!(
            TransferRow::new(&t, 0).status(),
            "Waiting for the recipient"
        );
        let mut to_contact = t.clone();
        to_contact.show_transfer_key = false;
        assert!(!TransferRow::new(&to_contact, 0).gives_transfer_key());
        assert_eq!(TransferRow::new(&to_contact, 0).status(), "Connecting");
        let receiving = transfer("d2", Direction::Receive, TransferState::Waiting);
        assert!(!TransferRow::new(&receiving, 0).gives_transfer_key());
    }

    /// The service gives the transfer key when a contact cannot be reached, a connection dropped or a code was
    /// refused, and says so in the message: the card shows both, as the Mac app does.
    #[test]
    fn a_card_with_the_transfer_key_still_says_why() {
        let why = "The connection dropped. Give the recipient the transfer key again to resume.";
        let mut t = transfer("d1", Direction::Send, TransferState::Waiting);
        t.message = Some(why.into());
        let row = TransferRow::new(&t, 0);
        assert!(row.gives_transfer_key());
        assert_eq!(row.note(), Some(why));
        // Pushed to a contact, the waiting line is the message: it is not said twice.
        t.show_transfer_key = false;
        assert_eq!(TransferRow::new(&t, 0).note(), None);
        t.state = TransferState::Transferring;
        assert_eq!(TransferRow::new(&t, 0).note(), Some(why));
        // At the end, the end says it.
        t.state = TransferState::Failed;
        assert_eq!(TransferRow::new(&t, 0).note(), None);
    }

    #[test]
    fn progress_does_not_redraw_the_body() {
        let t = transfer("d1", Direction::Send, TransferState::Transferring);
        let mut later = t.clone();
        later.done = 2_000_000;
        assert_ne!(TransferRow::new(&t, 1), TransferRow::new(&later, 5));
        assert_eq!(
            TransferRow::new(&t, 1).body_key(),
            TransferRow::new(&later, 5).body_key()
        );
        later.state = TransferState::Done;
        assert_ne!(
            TransferRow::new(&t, 1).body_key(),
            TransferRow::new(&later, 5).body_key()
        );
    }

    #[test]
    fn a_question_shows_its_page_and_notifies_once() {
        let mut d = Data::default();
        let t = transfer("d1", Direction::Send, TransferState::Waiting);
        assert_eq!(
            d.apply(Event::TransferUpdated {
                transfer: t.clone()
            }),
            [Effect::RefreshReach]
        );
        let asking = TransferInfo {
            state: TransferState::ConfirmCode,
            ..t
        };
        let effects = d.apply(Event::TransferUpdated {
            transfer: asking.clone(),
        });
        assert_eq!(effects[0], Effect::Show(Page::Transfers));
        assert!(matches!(&effects[1], Effect::Notify { title, body, .. }
            if title == "Check the code" && body.contains("holiday.zip") && !body.contains("123456")));
        assert_eq!(d.transfers_asking(), 1);
        // The same question again (a reconnect) is not asked twice.
        assert!(
            d.apply(Event::TransferUpdated { transfer: asking })
                .is_empty()
        );
    }

    /// The recipient's connection dropped, or the sender said the codes were not the same: the transfer waits
    /// again, and the next one to connect brings a new code, which is a new question.
    #[test]
    fn a_new_code_is_a_new_question() {
        let mut d = Data::default();
        let asking = transfer("d1", Direction::Send, TransferState::ConfirmCode);
        d.apply(Event::TransferUpdated {
            transfer: asking.clone(),
        });
        let waiting = TransferInfo {
            state: TransferState::Waiting,
            ..asking.clone()
        };
        assert!(
            d.apply(Event::TransferUpdated { transfer: waiting })
                .is_empty()
        );
        let again = TransferInfo {
            code: Some("222222".into()),
            ..asking
        };
        let effects = d.apply(Event::TransferUpdated { transfer: again });
        assert_eq!(effects[0], Effect::Show(Page::Transfers));
        assert!(matches!(&effects[1], Effect::Notify { title, .. } if title == "Check the code"));

        // An invite stays open after a code is declined; the next to join brings a new code.
        let invite = PairingInfo {
            code: Some("111111".into()),
            ..pairing("p1", PairingRole::Invite, PairingState::ConfirmCode)
        };
        d.apply(Event::PairingUpdated {
            pairing: invite.clone(),
        });
        let next = PairingInfo {
            code: Some("222222".into()),
            ..invite
        };
        let effects = d.apply(Event::PairingUpdated {
            pairing: next.clone(),
        });
        assert_eq!(effects[0], Effect::Show(Page::Contacts));
        assert!(matches!(&effects[1], Effect::Notify { title, .. } if title == "Check the code"));
        // The same code again is the same question.
        assert!(d.apply(Event::PairingUpdated { pairing: next }).is_empty());
    }

    #[test]
    fn questions_are_forgotten_when_their_transfer_finishes() {
        let mut d = Data::default();
        let asking = transfer("q1", Direction::Send, TransferState::ConfirmCode);
        d.apply(Event::TransferUpdated {
            transfer: asking.clone(),
        });
        d.apply(Event::TransferUpdated {
            transfer: TransferInfo {
                state: TransferState::Done,
                ..asking.clone()
            },
        });
        // Forgotten: the same question again is brought again.
        let effects = d.apply(Event::TransferUpdated { transfer: asking });
        assert_eq!(effects[0], Effect::Show(Page::Transfers));
    }

    #[test]
    fn a_finished_transfer_notifies_once_and_stops_its_speed() {
        let mut d = Data::default();
        let t = transfer("d1", Direction::Receive, TransferState::Transferring);
        d.apply(Event::TransferUpdated {
            transfer: t.clone(),
        });
        d.apply(Event::TransferProgress {
            id: "d1".into(),
            done: 2,
            total: 3,
            bytes_per_sec: 9,
        });
        assert_eq!(d.speeds.get("d1"), Some(&9));
        let done = TransferInfo {
            state: TransferState::Done,
            ..t
        };
        let effects = d.apply(Event::TransferUpdated {
            transfer: done.clone(),
        });
        assert!(matches!(&effects[..], [Effect::Notify { title, .. }] if title == "Received"));
        assert!(d.speeds.is_empty());
        assert!(
            d.apply(Event::TransferUpdated { transfer: done })
                .is_empty()
        );
        assert!(!d.busy());
        d.clear_finished();
        assert!(d.transfers.is_empty());
    }

    #[test]
    fn an_offer_names_who_offers() {
        let mut t = transfer("d1", Direction::Receive, TransferState::Offered);
        t.contact = Some("laptop".into());
        let Some(Effect::Notify { title, body, .. }) = transfer_notification(&t) else {
            panic!("an offer notifies");
        };
        assert_eq!(title, "Files offered");
        assert_eq!(body, "Laptop offers holiday.zip. Take it?");
    }

    #[test]
    fn downloads_count_and_notify() {
        let mut d = Data::default();
        d.apply(Event::ShareStarted { share: share("a1") });
        assert!(d.busy());
        let started = d.apply(Event::DownloadStarted {
            id: "a1".into(),
            from: "203.0.113.7".into(),
            resumed_at_percent: None,
        });
        assert!(matches!(&started[..], [Effect::Notify { title, body, .. }]
            if title == "Download started" && body == "report.pdf is downloading from 203.0.113.7."));
        assert_eq!(d.links.shares["a1"].active_downloads, 1);
        let done = d.apply(Event::DownloadCompleted {
            id: "a1".into(),
            completed: 2,
            max_downloads: 3,
        });
        assert!(
            matches!(&done[..], [Effect::Notify { body, .. }] if body == "report.pdf arrived (2 of 3).")
        );
        assert_eq!(d.links.shares["a1"].active_downloads, 0);
        assert_eq!(d.links.shares["a1"].completed, 2);
        let ended = d.apply(Event::ShareEnded {
            id: "a1".into(),
            reason: EndReason::LimitReached,
        });
        assert!(
            matches!(&ended[..], [Effect::Notice(_), Effect::Notify { title, body, .. }]
            if title == "Sharing ended"
                && body == "The link for report.pdf ended because the download limit was reached.")
        );
        assert!(!d.busy());
        // An unknown link says nothing.
        assert!(
            d.apply(Event::DownloadStarted {
                id: "zz".into(),
                from: "203.0.113.7".into(),
                resumed_at_percent: None,
            })
            .is_empty()
        );
    }

    #[test]
    fn a_resumed_download_is_not_told_again() {
        let mut d = Data::default();
        d.apply(Event::ShareStarted { share: share("a1") });
        let resumed = d.apply(Event::DownloadStarted {
            id: "a1".into(),
            from: "203.0.113.7".into(),
            resumed_at_percent: Some(40),
        });
        assert_eq!(resumed, []);
        assert_eq!(d.links.shares["a1"].active_downloads, 1);
    }

    #[test]
    fn why_a_link_ended_reads_well() {
        for (reason, body) in [
            (
                EndReason::Locked,
                "The link for report.pdf ended because of too many wrong passphrases.",
            ),
            (
                EndReason::Failed,
                "The link for report.pdf ended because of an error.",
            ),
        ] {
            let ended = link_notification(&LinkNews::Ended {
                id: "a1".into(),
                name: "report.pdf".into(),
                reason,
            });
            assert!(
                matches!(&ended, Some(Effect::Notify { body: b, .. }) if b == body),
                "{ended:?}"
            );
        }
    }

    #[test]
    fn a_links_activity_is_kept_while_it_runs() {
        let mut d = Data::default();
        let texts = |d: &Data| {
            let rows = d.link_rows();
            rows[0]
                .activity
                .iter()
                .map(|e| e.text.clone())
                .collect::<Vec<_>>()
        };
        let load = |d: &mut Data, shares| d.load(shares, Vec::new(), Vec::new(), Vec::new());
        load(&mut d, vec![share("a1")]);
        assert_eq!(texts(&d), ["Sharing started."]);
        d.apply(Event::WrongPassphrase {
            id: "a1".into(),
            count: 1,
            max: 5,
        });
        d.apply(Event::ShareChanged {
            share: ShareInfo {
                max_downloads: 4,
                ..share("a1")
            },
        });
        // Connected again, with the link still there.
        load(&mut d, vec![share("a1")]);
        assert_eq!(
            texts(&d),
            [
                "Sharing started.",
                "Wrong passphrase typed (1 of 5).",
                "Now allows 4 downloads."
            ]
        );
        d.apply(Event::ShareEnded {
            id: "a1".into(),
            reason: EndReason::Stopped,
        });
        assert!(d.activity.of("a1").is_empty());
        load(&mut d, vec![share("b2")]);
        load(&mut d, Vec::new());
        assert!(d.activity.of("b2").is_empty(), "ended while away");
        // Both are in the history, newest first, with all of it.
        let ended = d.ended_rows();
        assert_eq!(ended.len(), 2);
        assert!(ended[0].detail.starts_with("Service stopped · "));
        assert!(ended[0].ended.ends_with(". The sharing service stopped."));
        assert_eq!(ended[1].id, "a1");
        assert_eq!(ended[1].downloads, "1 of 3");
        let last = &ended[1].activity.last().unwrap().text;
        assert_eq!(last, "Sharing ended. You stopped it.");
        assert_eq!(ended[1].activity.len(), 4);
    }

    #[test]
    fn what_ended_is_there_at_the_next_launch() {
        let dir = tempfile::tempdir().unwrap();
        let launch = || Data::with_history(History::at(dir.path().join("history.json")));
        let mut d = launch();
        for i in 0..=LIMIT {
            let id = format!("s{i}");
            d.apply(Event::ShareStarted { share: share(&id) });
            d.apply(Event::ShareEnded {
                id,
                reason: EndReason::Expired,
            });
        }
        // Not in the list: nothing ended.
        d.apply(Event::ShareEnded {
            id: "unknown".into(),
            reason: EndReason::Expired,
        });
        for state in [TransferState::Waiting, TransferState::Done] {
            d.apply(Event::TransferUpdated {
                transfer: transfer("d1", Direction::Send, state),
            });
        }
        let lost = transfer("d2", Direction::Receive, TransferState::Transferring);
        d.apply(Event::TransferUpdated { transfer: lost });

        // The one under way is not over yet.
        let mut d = launch();
        assert!(d.links.shares.is_empty() && !d.busy());
        assert_eq!(d.ended.len(), LIMIT);
        assert_eq!(d.ended[0].id, "s100");
        assert_eq!(d.ended[LIMIT - 1].id, "s1", "the oldest went");
        let rows = d.transfer_rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].activity.len(), 2);
        assert!(rows[0].transfer_key.is_empty() && rows[0].code.is_empty());

        // One lost with the service is kept, as failed.
        let lost = transfer("d2", Direction::Receive, TransferState::Transferring);
        d.apply(Event::TransferUpdated { transfer: lost });
        d.load(Vec::new(), Vec::new(), Vec::new(), Vec::new());
        assert_eq!(launch().transfers["d2"].state, TransferState::Failed);

        d.forget("d1");
        d.forget_ended("s100");
        let mut d = launch();
        assert!(!d.transfers.contains_key("d1"));
        assert_eq!(d.ended[0].id, "s99");
        d.clear_finished();
        d.clear_ended();
        let d = launch();
        assert!(d.transfers.is_empty() && d.ended.is_empty());
    }

    #[test]
    fn links_are_newest_first_and_invites_oldest_first() {
        let mut d = Data::default();
        let shares = [("a", 2), ("b", 3), ("c", 1)].map(|(id, created_at)| ShareInfo {
            created_at,
            ..share(id)
        });
        let pairings = [("a", 2), ("b", 3), ("c", 1)].map(|(id, created_at)| PairingInfo {
            created_at,
            ..pairing(id, PairingRole::Invite, PairingState::Waiting)
        });
        d.load(shares.into(), Vec::new(), Vec::new(), pairings.into());
        let links: Vec<String> = d.link_rows().into_iter().map(|r| r.id).collect();
        assert_eq!(links, ["b", "a", "c"]);
        let invites: Vec<String> = d.pairing_rows().into_iter().map(|r| r.id).collect();
        assert_eq!(invites, ["c", "a", "b"]);
    }

    #[test]
    fn a_link_shows_how_far_its_download_has_come() {
        let mut d = Data::default();
        d.apply(Event::ShareStarted { share: share("a1") });
        d.apply(Event::DownloadStarted {
            id: "a1".into(),
            from: "203.0.113.7".into(),
            resumed_at_percent: None,
        });
        assert_eq!(d.link_rows()[0].progress, "");
        let progress = d.apply(Event::Progress {
            id: "a1".into(),
            sent: 1_200_000,
            len: 2_400_000,
            bytes_per_sec: 300_000,
        });
        assert!(progress.is_empty());
        let row = &d.link_rows()[0];
        assert!((row.fraction - 0.5).abs() < 1e-9);
        assert_eq!(row.progress, "50% · 1.2 MB of 2.4 MB · 300.0 KB/s");
        // Done, the bar goes; a link that is not known draws none.
        d.apply(Event::DownloadCompleted {
            id: "a1".into(),
            completed: 2,
            max_downloads: 3,
        });
        assert_eq!(d.link_rows()[0].progress, "");
        d.apply(Event::Progress {
            id: "zz".into(),
            sent: 1,
            len: 2,
            bytes_per_sec: 1,
        });
        assert_eq!(d.link_rows().len(), 1);
        // A download that stops halfway takes its bar with it, once no other runs.
        d.apply(Event::DownloadStarted {
            id: "a1".into(),
            from: "203.0.113.7".into(),
            resumed_at_percent: None,
        });
        d.apply(Event::Progress {
            id: "a1".into(),
            sent: 1,
            len: 2,
            bytes_per_sec: 1,
        });
        d.apply(Event::DownloadInterrupted {
            id: "a1".into(),
            percent: 50,
        });
        assert_eq!(d.link_rows()[0].progress, "");
    }

    #[test]
    fn a_wrong_passphrase_is_told() {
        let mut d = Data::default();
        let mut s = share("a1");
        s.passphrase = true;
        d.apply(Event::ShareStarted { share: s });
        assert_eq!(
            d.apply(Event::WrongPassphrase {
                id: "a1".into(),
                count: 2,
                max: 5,
            }),
            [Effect::Notice(
                "Someone typed a wrong passphrase for report.pdf (2 of 5).".into()
            )]
        );
    }

    #[test]
    fn a_pairing_asks_once_and_its_end_is_told() {
        let mut d = Data::default();
        let p = pairing("p1", PairingRole::Invite, PairingState::Waiting);
        assert!(
            d.apply(Event::PairingUpdated { pairing: p.clone() })
                .is_empty()
        );
        assert!(d.busy());
        let asking = PairingInfo {
            state: PairingState::ConfirmCode,
            ..p.clone()
        };
        let effects = d.apply(Event::PairingUpdated {
            pairing: asking.clone(),
        });
        assert_eq!(effects[0], Effect::Show(Page::Contacts));
        assert!(matches!(&effects[1], Effect::Notify { body, .. }
            if body == "Laptop wants to become a contact. Compare the code."));
        assert_eq!(d.pairings_asking(), 1);
        assert!(
            d.apply(Event::PairingUpdated { pairing: asking })
                .is_empty()
        );
        let done = PairingInfo {
            state: PairingState::Done,
            message: Some("Laptop is a contact now.".into()),
            ..p.clone()
        };
        assert_eq!(
            d.apply(Event::PairingUpdated { pairing: done }),
            [Effect::Notice("Laptop is a contact now.".into())]
        );
        assert!(d.pairings.is_empty());
        // A cancelled pairing goes quietly.
        d.apply(Event::PairingUpdated { pairing: p.clone() });
        let cancelled = PairingInfo {
            state: PairingState::Cancelled,
            message: Some("Cancelled.".into()),
            ..p
        };
        assert!(
            d.apply(Event::PairingUpdated { pairing: cancelled })
                .is_empty()
        );
    }

    #[test]
    fn a_pairing_card_names_its_side() {
        let p = pairing("p1", PairingRole::Join, PairingState::ShowCode);
        assert_eq!(PairingRow::new(&p).title(), "Joining Laptop");
        let mut p = pairing("p1", PairingRole::Invite, PairingState::Waiting);
        p.peer = None;
        let row = PairingRow::new(&p);
        assert_eq!(row.title(), "Inviting a contact");
        assert_eq!(row.peer, "the other person");
    }

    #[test]
    fn what_the_service_lost_is_marked_failed_on_load() {
        let mut d = Data::default();
        d.apply(Event::TransferUpdated {
            transfer: transfer("d1", Direction::Send, TransferState::Transferring),
        });
        d.load(Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let t = &d.transfers["d1"];
        assert_eq!(t.state, TransferState::Failed);
        assert_eq!(
            t.message.as_deref(),
            Some("The sharing service stopped before it finished.")
        );
    }

    #[test]
    fn a_speed_is_kept_only_for_a_transfer_under_way() {
        let mut d = Data::default();
        let progress = |id: &str| Event::TransferProgress {
            id: id.into(),
            done: 2,
            total: 3,
            bytes_per_sec: 9,
        };
        d.apply(progress("gone"));
        assert!(d.speeds.is_empty());
        let t = transfer("d1", Direction::Send, TransferState::Transferring);
        d.apply(Event::TransferUpdated {
            transfer: t.clone(),
        });
        d.apply(progress("d1"));
        assert_eq!(d.speeds.get("d1"), Some(&9));
        // Connected again: the speed from before says nothing about now.
        d.load(Vec::new(), vec![t], Vec::new(), Vec::new());
        assert!(d.speeds.is_empty());
    }

    #[test]
    fn recipients_start_with_a_one_off_transfer_key() {
        let mut d = Data::default();
        d.apply(Event::ContactsChanged {
            contacts: vec![ContactInfo {
                id: "c1".into(),
                name: "Laptop".into(),
                addrs: Vec::new(),
                paired_at: 0,
                last_seen: 0,
            }],
        });
        assert_eq!(
            d.recipients(),
            [
                (ONE_OFF.to_owned(), None),
                ("Laptop".to_owned(), Some("c1".to_owned()))
            ]
        );
        assert_eq!(d.contact_rows()[0].seen, "Not seen yet");
    }

    #[test]
    fn transfers_are_newest_first_and_forgotten_one_by_one() {
        let mut d = Data::default();
        let mut old = transfer("d1", Direction::Send, TransferState::Done);
        old.created_at = 1;
        let new = transfer("d2", Direction::Send, TransferState::Done);
        d.load(Vec::new(), vec![old, new], Vec::new(), Vec::new());
        let ids: Vec<String> = d.transfer_rows().into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["d2", "d1"]);
        d.forget("d2");
        assert_eq!(d.transfer_rows().len(), 1);
    }

    #[test]
    fn pages_and_kinds_have_names() {
        for page in Page::ALL {
            assert_eq!(Page::from_id(page.id()), Some(page));
        }
        assert_eq!(Page::from_id("settings"), None);
        assert_eq!(SendKind::Network.button(), "Make curl Command");
        assert!(SendKind::Direct.private() && !SendKind::Link.private());
        assert_eq!(compact(" qf1-ab\n cd "), "qf1-abcd");
        assert_eq!(capital("the sender"), "The sender");
    }
}
