//! The control API's JSON types, shared by the daemon and its clients. The Swift app mirrors these as
//! Codable types, so a change here is a change to the protocol.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Any answer the API sends as JSON.
pub trait Serializable: Serialize {}
impl<T: Serialize> Serializable for T {}

/// The body of `POST /v1/shares`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateShare {
    /// An absolute path to a file or folder.
    pub path: PathBuf,
    pub expires_secs: u64,
    pub max_downloads: u32,
    /// Only these email addresses (or `*@domain`) may open the link, after a PIN Cloudflare emails them.
    #[serde(default)]
    pub allow: Vec<String>,
    /// A passphrase the recipient must type before downloading.
    #[serde(default)]
    pub passphrase: Option<String>,
    /// Serve on localhost only, with no tunnel. For testing.
    #[serde(default)]
    pub local: bool,
    /// For a folder: share only these, given relative to the folder (a folder among them brings everything
    /// in it). Empty shares the whole folder.
    #[serde(default)]
    pub include: Vec<PathBuf>,
    /// A plain link, which Cloudflare can read: only for a recipient without a current browser (curl, say).
    /// Off, the default, the file is sealed end to end and the link carries the key after `#`.
    #[serde(default)]
    pub open: bool,
    /// A network link: served over HTTPS on this machine's own address, for a device on the same network
    /// with only curl. No Cloudflare, no port opened in the router; the answer carries the curl command.
    #[serde(default)]
    pub network: bool,
}

/// The body of `PATCH /v1/shares/{id}`: more downloads or more time for a share that is running.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChangeShare {
    #[serde(default)]
    pub add_downloads: u32,
    #[serde(default)]
    pub extend_secs: u64,
}

/// The body of `POST /v1/transfers/send`: send a file or folder straight to another QuicFiles, end to
/// end encrypted, with nobody in between. The answer carries the transfer key to give the recipient.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendDirect {
    pub path: PathBuf,
    /// For a folder: only these, relative to it. Empty sends all of it.
    #[serde(default)]
    pub include: Vec<PathBuf>,
    /// A contact (by id) to push to. Without one, the answer's transfer key is for the owner to give.
    #[serde(default)]
    pub to: Option<String>,
}

/// The body of `POST /v1/transfers/receive`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReceiveDirect {
    /// The transfer key from the sender, starting with `qf1-`. Also read as `ticket`, its name before 0.3.
    #[serde(alias = "ticket")]
    pub transfer_key: String,
    /// The folder to save in.
    pub dest: PathBuf,
}

/// The body of `POST /v1/transfers/{id}/answer`: the owner's answer to what the transfer waits for. When
/// sending, whether the recipient read the same code; when receiving, whether to take what is offered.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Answer {
    pub accept: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Send,
    Receive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferState {
    /// Sending: waiting for the recipient to connect with the transfer key. Receiving: connecting to the sender.
    Waiting,
    /// Sending: someone connected with the transfer key; the owner checks `code` with the recipient and answers.
    ConfirmCode,
    /// Receiving: connected; the owner reads `code` to the sender, who confirms it.
    ShowCode,
    /// Receiving: the sender confirmed; the owner sees `files` and answers whether to take them.
    Offered,
    Transferring,
    /// Every file arrived and matched its checksum.
    Done,
    Failed,
    Cancelled,
}

impl TransferState {
    pub fn is_finished(self) -> bool {
        matches!(
            self,
            TransferState::Done | TransferState::Failed | TransferState::Cancelled
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferFile {
    pub path: String,
    pub size: u64,
}

/// A direct transfer as the daemon reports it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferInfo {
    pub id: String,
    pub direction: Direction,
    /// What is sent: the file's or folder's name. When receiving, empty until the sender offers.
    pub name: String,
    /// Sending: what is sent. Receiving: the folder to save in.
    pub path: PathBuf,
    /// Sending: the transfer key to give the recipient. Also read as `ticket`, its name before 0.3.
    #[serde(default, alias = "ticket")]
    pub transfer_key: Option<String>,
    /// Sending: whether someone on another network can reach this machine.
    pub reachable_from_internet: bool,
    pub state: TransferState,
    /// The code the two compare, once someone connected.
    pub code: Option<String>,
    /// What is sent; when receiving, known once offered.
    pub files: Vec<TransferFile>,
    pub total: u64,
    /// Bytes that have arrived (or gone out) so far.
    pub done: u64,
    /// The latest thing that happened, or why it failed.
    pub message: Option<String>,
    /// Receiving: where it was saved, once done.
    pub saved: Option<PathBuf>,
    /// The contact on the other side, by the name the owner knows it by.
    #[serde(default)]
    pub contact: Option<String>,
    /// Sending: whether the owner should give the transfer key (always without a contact; with one, only when the
    /// contact could not be reached directly).
    #[serde(default, alias = "show_ticket")]
    pub show_transfer_key: bool,
    /// Unix seconds.
    pub created_at: u64,
}

/// A contact: a machine paired with this one, that files go to and come from without transfer keys or codes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactInfo {
    pub id: String,
    pub name: String,
    /// Where it was last seen.
    pub addrs: Vec<String>,
    /// Unix seconds.
    pub paired_at: u64,
    /// Unix seconds.
    pub last_seen: u64,
}

/// The body of `PATCH /v1/contacts/{id}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenameContact {
    pub name: String,
}

/// This machine, as its contacts know it: `GET /v1/me`, and the body of `PUT /v1/me`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeInfo {
    /// The name contacts see.
    pub name: String,
    /// The UDP port direct transfers use; the same every time, so contacts find this machine again.
    pub port: u16,
    /// The router's public address, when a port is forwarded by hand.
    #[serde(default)]
    pub public: Option<std::net::IpAddr>,
    /// Where files from contacts are saved.
    pub receive_dir: PathBuf,
    /// Answers only: whether someone on another network can reach this machine, once it has listened.
    #[serde(default)]
    pub reachable_from_internet: Option<bool>,
}

/// The body of `POST /v1/pairings/join`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinPairing {
    /// The invite from the other side, starting with `qf1p-`.
    pub invite: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingRole {
    /// This machine made the invite.
    Invite,
    /// This machine joins with an invite from the other side.
    Join,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingState {
    /// Inviting: waiting for the other side. Joining: connecting.
    Waiting,
    /// Inviting: the other side connected; the owner checks `code` with them and answers.
    ConfirmCode,
    /// Joining: the owner reads `code` to the other side, who confirms it.
    ShowCode,
    /// Paired: `peer` is a contact now.
    Done,
    Failed,
    Cancelled,
}

impl PairingState {
    pub fn is_finished(self) -> bool {
        matches!(
            self,
            PairingState::Done | PairingState::Failed | PairingState::Cancelled
        )
    }
}

/// Two machines becoming contacts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingInfo {
    pub id: String,
    pub role: PairingRole,
    pub state: PairingState,
    pub code: Option<String>,
    /// Inviting: the invite to give the other side.
    pub invite: Option<String>,
    /// The other side's name, once known.
    pub peer: Option<String>,
    pub message: Option<String>,
    /// Unix seconds.
    pub created_at: u64,
}

/// A share as the daemon reports it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareInfo {
    pub id: String,
    /// The name the recipient's browser saves the file as.
    pub name: String,
    /// What was shared, as given.
    pub path: PathBuf,
    pub len: u64,
    /// Number of files, when a folder was zipped.
    pub zipped_files: Option<usize>,
    pub sha256: String,
    pub link: String,
    /// Unix seconds.
    pub created_at: u64,
    /// Unix seconds.
    pub expires_at: u64,
    pub max_downloads: u32,
    pub completed: u32,
    pub allow: Vec<String>,
    pub passphrase: bool,
    /// Downloads running now.
    pub active_downloads: u32,
    /// Sealed end to end: Cloudflare carries the file but cannot read it.
    #[serde(default)]
    pub sealed: bool,
    /// A network link's command for the other machine's terminal: curl, pinned to this link's key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curl: Option<String>,
    /// The same for a Windows terminal (PowerShell or the Command Prompt): `curl.exe`, quoted for them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curl_windows: Option<String>,
    /// The link does not open yet: Cloudflare has not published its name. `LinkReady` tells when it has.
    #[serde(default)]
    pub pending: bool,
}

/// Events on `GET /v1/events`, sent as Server-Sent Events with this JSON as data.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    ShareStarted {
        share: ShareInfo,
    },
    DownloadStarted {
        id: String,
        from: String,
        resumed_at_percent: Option<u64>,
    },
    /// Twice a second while a download runs. `sent` is the furthest byte sent.
    Progress {
        id: String,
        sent: u64,
        len: u64,
        bytes_per_sec: u64,
    },
    DownloadCompleted {
        id: String,
        completed: u32,
        max_downloads: u32,
    },
    DownloadInterrupted {
        id: String,
        percent: u64,
    },
    WrongPassphrase {
        id: String,
        count: u32,
        max: u32,
    },
    ShareEnded {
        id: String,
        reason: EndReason,
    },
    /// Cloudflare has published the name of a link that was `pending`: it opens now.
    LinkReady {
        id: String,
    },
    /// The owner allowed more downloads or more time.
    ShareChanged {
        share: ShareInfo,
    },
    /// A direct transfer started or changed state.
    TransferUpdated {
        transfer: TransferInfo,
    },
    /// Twice a second while a direct transfer moves bytes.
    TransferProgress {
        id: String,
        done: u64,
        total: u64,
        bytes_per_sec: u64,
    },
    /// A pairing started or changed state.
    PairingUpdated {
        pairing: PairingInfo,
    },
    /// A contact was added, renamed, removed or seen; all of them, as they are now.
    ContactsChanged {
        contacts: Vec<ContactInfo>,
    },
}

impl Event {
    pub fn share_id(&self) -> &str {
        match self {
            Event::ShareStarted { share } | Event::ShareChanged { share } => &share.id,
            Event::LinkReady { id }
            | Event::DownloadStarted { id, .. }
            | Event::Progress { id, .. }
            | Event::DownloadCompleted { id, .. }
            | Event::DownloadInterrupted { id, .. }
            | Event::WrongPassphrase { id, .. }
            | Event::ShareEnded { id, .. }
            | Event::TransferProgress { id, .. } => id,
            Event::TransferUpdated { transfer } => &transfer.id,
            Event::PairingUpdated { pairing } => &pairing.id,
            Event::ContactsChanged { .. } => "",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    LimitReached,
    Expired,
    Stopped,
    /// Too many wrong passphrases.
    Locked,
    Failed,
}

impl EndReason {
    /// Why sharing ended, to follow "because".
    pub fn describe(self) -> &'static str {
        match self {
            EndReason::LimitReached => "the download limit was reached",
            EndReason::Expired => "the link expired",
            EndReason::Stopped => "it was stopped",
            EndReason::Locked => "of too many wrong passphrases",
            EndReason::Failed => "of an error",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Health {
    pub version: String,
    pub pid: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command line or app from before 0.3 sends `ticket`, and one talking to an older service reads it.
    #[test]
    fn the_transfer_key_is_read_by_its_old_name_too() {
        let req: ReceiveDirect =
            serde_json::from_str(r#"{"ticket":"qf1-abc","dest":"/tmp/in"}"#).unwrap();
        assert_eq!(req.transfer_key, "qf1-abc");
        let info: TransferInfo = serde_json::from_str(
            r#"{"id":"d1","direction":"send","name":"a","path":"/a","ticket":"qf1-abc",
                "reachable_from_internet":false,"state":"waiting","code":null,"files":[],"total":0,
                "done":0,"message":null,"saved":null,"show_ticket":true,"created_at":0}"#,
        )
        .unwrap();
        assert_eq!(info.transfer_key.as_deref(), Some("qf1-abc"));
        assert!(info.show_transfer_key);
    }

    #[test]
    fn events_are_tagged_json() {
        let e = Event::ShareEnded {
            id: "ab12cd34".into(),
            reason: EndReason::LimitReached,
        };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"type":"share_ended","id":"ab12cd34","reason":"limit_reached"}"#
        );
    }
}
