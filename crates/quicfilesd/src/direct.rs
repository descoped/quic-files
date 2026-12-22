//! Direct transfers, contacts and pairing: files straight to or from another QuicFiles, end to end
//! encrypted, with nobody in between.
//!
//! The daemon keeps one node: an endpoint with this machine's own key (from the system's keystore) on a
//! port that stays the same, so contacts find it again. It is opened the first time it is needed, and when
//! the daemon starts if there are contacts, so they can push files here. Each transfer and pairing runs in
//! the background; the app follows it through events and answers its questions (does the code match, take
//! these files?) with `POST …/answer`.

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use quicfiles_core::{
    api::{
        ContactInfo, Direction, Event, JoinPairing, MeInfo, PairingInfo, PairingRole, PairingState,
        ReceiveDirect, SendDirect, TransferFile, TransferInfo, TransferState,
    },
    util::{self, random_hex},
};
use quicfiles_secure::{
    Book, Contact, EndpointId, IncomingPush, Invite, Inviting, Listen, Manifest, Me, Node, Paired,
    PushTo, ReceiveEvent, SendEvent, Sender, TransferKey, contacts,
};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

/// How often progress is reported.
const PROGRESS_EVERY: Duration = Duration::from_millis(500);

/// Something under way that may ask the owner a question: a transfer or a pairing.
struct Asking<T> {
    info: Mutex<T>,
    /// Waits for the owner's answer, when it asks.
    answer: Mutex<Option<oneshot::Sender<bool>>>,
    cancel: CancellationToken,
    events: broadcast::Sender<Event>,
    event: fn(T) -> Event,
}

impl<T: Clone> Asking<T> {
    fn info(&self) -> T {
        self.info.lock().expect("info lock").clone()
    }

    /// Changes it and tells the app.
    fn update(&self, change: impl FnOnce(&mut T)) {
        let info = {
            let mut info = self.info.lock().expect("info lock");
            change(&mut info);
            info.clone()
        };
        let _ = self.events.send((self.event)(info));
    }

    /// Changes it and tells the app, as [`Asking::update`], for news that may arrive late: `change` is told
    /// whether a question waits for the owner's answer meanwhile, which the news must then leave on screen.
    fn update_late(&self, change: impl FnOnce(&mut T, bool)) {
        let answer = self.answer.lock().expect("answer lock");
        self.update(|info| change(info, answer.is_some()));
    }

    /// Puts a question to the owner (`change` says which) and waits for the answer. No answer, or a cancel,
    /// is no.
    async fn ask(&self, change: impl FnOnce(&mut T)) -> bool {
        let (tx, rx) = oneshot::channel();
        {
            // Under the answer's lock, so that `update_late` sees the question and what it shows together.
            let mut answer = self.answer.lock().expect("answer lock");
            *answer = Some(tx);
            self.update(change);
        }
        tokio::select! {
            answer = rx => answer.unwrap_or(false),
            () = self.cancel.cancelled() => false,
        }
    }

    fn answer(&self, accept: bool) -> Result<()> {
        let Some(tx) = self.answer.lock().expect("answer lock").take() else {
            bail!("it is not waiting for an answer");
        };
        let _ = tx.send(accept);
        Ok(())
    }
}

type Transfer = Asking<TransferInfo>;
type Pairing = Asking<PairingInfo>;

enum Ending {
    Done(Option<PathBuf>),
    Cancelled(String),
}

pub struct Direct {
    home: PathBuf,
    /// Whether the machine's key is kept in the system's keystore; not for a test daemon.
    keystore: bool,
    events: broadcast::Sender<Event>,
    book: Mutex<Book>,
    node: tokio::sync::Mutex<Option<Arc<Node>>>,
    transfers: Mutex<HashMap<String, Arc<Transfer>>>,
    pairings: Mutex<HashMap<String, Arc<Pairing>>>,
    stop: CancellationToken,
    tasks: TaskTracker,
}

impl Direct {
    pub fn new(
        home: PathBuf,
        keystore: bool,
        events: broadcast::Sender<Event>,
        stop: CancellationToken,
        tasks: TaskTracker,
    ) -> Result<Arc<Direct>> {
        let book = Book::load(&home.join("contacts.json"))?;
        Ok(Arc::new(Direct {
            home,
            keystore,
            events,
            book: Mutex::new(book),
            node: tokio::sync::Mutex::default(),
            transfers: Mutex::default(),
            pairings: Mutex::default(),
            stop,
            tasks,
        }))
    }

    /// With contacts, opens the node at once, so they can push files here.
    pub fn start(self: &Arc<Self>) {
        if self.book().contacts.is_empty() {
            return;
        }
        let this = self.clone();
        self.tasks.spawn(async move {
            if let Err(e) = this.node().await {
                crate::log(format!("direct transfers cannot listen: {e:#}"));
            }
        });
    }

    fn book(&self) -> std::sync::MutexGuard<'_, Book> {
        self.book.lock().expect("book lock")
    }

    fn save(&self, book: &Book) -> Result<()> {
        book.save(&self.home.join("contacts.json"))
    }

    /// Saves what goes on working until the next start if it cannot be saved, so nothing stops for it.
    fn save_or_log(&self, book: &Book) {
        if let Err(e) = self.save(book) {
            crate::log(format!("contacts.json could not be saved: {e:#}"));
        }
    }

    /// This machine's settings, made with defaults the first time.
    fn me(&self) -> Me {
        let mut book = self.book();
        if let Some(me) = &book.me {
            return me.clone();
        }
        let me = Me {
            name: default_name(),
            port: contacts::new_port(),
            public: None,
            receive_dir: Some(downloads()),
        };
        book.me = Some(me.clone());
        self.save_or_log(&book);
        me
    }

    /// The node, opened the first time it is needed.
    async fn node(self: &Arc<Self>) -> Result<Arc<Node>> {
        let mut slot = self.node.lock().await;
        if let Some(node) = slot.as_ref() {
            return Ok(node.clone());
        }
        let me = self.me();
        let key = {
            let (file, keystore) = (self.home.join("identity.key"), self.keystore);
            tokio::task::spawn_blocking(move || contacts::identity(&file, keystore)).await??
        };
        let listen = Listen {
            port: Some(me.port),
            public: me.public.map(|ip| SocketAddr::new(ip, me.port)),
            // The tests never listen on the network.
            loopback: cfg!(test),
        };
        let (node, inbox) = match Node::bind(key.clone(), &listen).await {
            Ok(bound) => bound,
            // The usual port is taken by something else: another one, kept from now on, once it is known to
            // work: contacts know the usual one. Not when a port is forwarded by hand: that one is the only
            // way in.
            Err(e) if me.public.is_none() => {
                let port = contacts::new_port();
                let other = Listen {
                    port: Some(port),
                    ..listen
                };
                let bound = Node::bind(key, &other).await?;
                crate::log(format!("port {} is taken ({e:#}); using {port}", me.port));
                let mut book = self.book();
                if let Some(me) = book.me.as_mut() {
                    me.port = port;
                }
                self.save_or_log(&book);
                bound
            }
            Err(e) => return Err(e),
        };
        node.set_contacts(self.book().contacts.iter().map(|c| c.id));
        crate::log(format!(
            "direct transfers listen on {} ({})",
            node.addrs()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", "),
            if node.reachable_from_internet() {
                "reachable from the internet"
            } else {
                "this network only"
            }
        ));
        let this = self.clone();
        self.tasks.spawn(async move { this.inbox(inbox).await });
        *slot = Some(node.clone());
        Ok(node)
    }

    // MARK: Me and contacts

    pub fn me_info(&self) -> MeInfo {
        let me = self.me();
        let reachable = self
            .node
            .try_lock()
            .ok()
            .and_then(|n| n.as_ref().map(|n| n.reachable_from_internet()));
        MeInfo {
            name: me.name,
            port: me.port,
            public: me.public,
            receive_dir: me.receive_dir.unwrap_or_else(downloads),
            reachable_from_internet: reachable,
        }
    }

    pub async fn set_me(self: &Arc<Self>, new: MeInfo) -> Result<MeInfo> {
        let name = new.name.trim();
        if name.is_empty() || name.chars().count() > 64 {
            bail!("the name must have 1 to 64 characters");
        }
        if new.port < 1024 {
            bail!("the port must be 1024 or above");
        }
        util::validate_local_path(&new.receive_dir)?;
        if !new.receive_dir.is_dir() {
            bail!("{} is not a folder", new.receive_dir.display());
        }
        let old = self.me();
        // The public address opens the node to the internet: only an address the internet can reach
        // belongs there. A private one typed by mistake would admit the internet for nothing. Checked
        // only when it changes, so one saved by an older version does not block a rename.
        if let Some(ip) = new.public
            && new.public != old.public
            && !util::is_public(ip)
        {
            bail!(
                "{ip} is not a public address; leave the field empty unless you forwarded the port"
            );
        }
        // The node takes its port and its reach when it opens, and it can only open again when nothing runs
        // through it. Saved now but applied later, a cleared public address would go on admitting the
        // internet while the settings say otherwise.
        let reopen = (old.port, old.public) != (new.port, new.public);
        if reopen && !self.is_idle() {
            bail!(
                "the port and the public address can change once no transfer or pairing is under way; \
                 finish or cancel those first"
            );
        }
        let me = Me {
            name: name.to_owned(),
            port: new.port,
            public: new.public,
            receive_dir: Some(new.receive_dir),
        };
        {
            let mut book = self.book();
            book.me = Some(me.clone());
            self.save(&book)?;
        }
        // A new port or public address takes effect when the node opens again, at once. (Should a transfer
        // have started since the check above, it is not cut off: the change then waits for a restart.)
        if reopen && self.is_idle() {
            // In a task of its own: it goes through even when nobody waits for the answer any more.
            let this = self.clone();
            self.tasks
                .spawn(async move { this.reopen(old).await })
                .await??;
        }
        Ok(self.me_info())
    }

    /// Opens the node again with the settings as they are now, if it was open or there are contacts. If it
    /// cannot be, `old` stays, as contacts reach this machine there, and the error says why.
    async fn reopen(self: &Arc<Self>, old: Me) -> Result<()> {
        let open = self.node.lock().await.take();
        if open.is_none() && self.book().contacts.is_empty() {
            return Ok(());
        }
        if let Some(node) = open {
            node.close().await;
        }
        let Err(e) = self.node().await else {
            return Ok(());
        };
        {
            let mut book = self.book();
            book.me = Some(old);
            self.save_or_log(&book);
        }
        self.start();
        Err(e.context("the settings were not changed"))
    }

    fn is_idle(&self) -> bool {
        self.transfers.lock().expect("transfers lock").is_empty()
            && self.pairings.lock().expect("pairings lock").is_empty()
    }

    pub fn contacts(&self) -> Vec<ContactInfo> {
        self.book().contacts.iter().map(contact_info).collect()
    }

    pub fn rename_contact(&self, id: &str, name: &str) -> Result<ContactInfo> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 64 {
            bail!("the name must have 1 to 64 characters");
        }
        let info = {
            let mut book = self.book();
            let contact = book
                .contacts
                .iter_mut()
                .find(|c| c.id.to_string() == id)
                .context("no such contact")?;
            contact.name = name.to_owned();
            let info = contact_info(contact);
            self.save(&book)?;
            info
        };
        self.contacts_changed();
        Ok(info)
    }

    pub async fn remove_contact(&self, id: &str) -> Result<()> {
        let ids: Vec<EndpointId> = {
            let mut book = self.book();
            let before = book.contacts.len();
            book.contacts.retain(|c| c.id.to_string() != id);
            if book.contacts.len() == before {
                bail!("no such contact");
            }
            self.save(&book)?;
            book.contacts.iter().map(|c| c.id).collect()
        };
        if let Some(node) = self.node.lock().await.as_ref() {
            node.set_contacts(ids);
        }
        self.contacts_changed();
        Ok(())
    }

    /// Every contact's name, by key.
    fn names(&self) -> HashMap<EndpointId, String> {
        self.book()
            .contacts
            .iter()
            .map(|c| (c.id, c.name.clone()))
            .collect()
    }

    fn contact(&self, id: &str) -> Result<Contact> {
        self.book()
            .contacts
            .iter()
            .find(|c| c.id.to_string() == id)
            .cloned()
            .context("no such contact")
    }

    fn contacts_changed(&self) {
        let _ = self.events.send(Event::ContactsChanged {
            contacts: self.contacts(),
        });
    }

    /// A contact was heard from at these addresses: remembered, for the next time it is sent to.
    fn seen(&self, id: EndpointId, addrs: Vec<SocketAddr>) -> Option<String> {
        let name = {
            let mut book = self.book();
            let contact = book.contacts.iter_mut().find(|c| c.id == id)?;
            if !addrs.is_empty() {
                contact.addrs = addrs;
            }
            contact.last_seen = now_secs();
            let name = contact.name.clone();
            self.save_or_log(&book);
            name
        };
        self.contacts_changed();
        Some(name)
    }

    /// Takes the other machine in as a contact, and returns its name, and whether it was saved.
    fn paired(&self, node: &Node, paired: Paired) -> (String, Result<()>) {
        let (ids, saved): (Vec<EndpointId>, _) = {
            let mut book = self.book();
            book.add(Contact {
                id: paired.id,
                name: paired.name.clone(),
                addrs: paired.addrs,
                paired_at: now_secs(),
                last_seen: now_secs(),
            });
            let saved = self.save(&book);
            (book.contacts.iter().map(|c| c.id).collect(), saved)
        };
        node.set_contacts(ids);
        self.contacts_changed();
        let name = self
            .book()
            .contact(&paired.id)
            .map_or(paired.name, |c| c.name.clone());
        (name, saved)
    }

    // MARK: Transfers

    pub fn transfers(&self) -> Vec<TransferInfo> {
        let mut list: Vec<TransferInfo> = self
            .transfers
            .lock()
            .expect("transfers lock")
            .values()
            .map(|t| t.info())
            .collect();
        list.sort_by_key(|t| t.created_at);
        list
    }

    pub fn transfer(&self, id: &str) -> Option<TransferInfo> {
        self.transfers
            .lock()
            .expect("transfers lock")
            .get(id)
            .map(|t| t.info())
    }

    pub fn answer_transfer(&self, id: &str, accept: bool) -> Result<()> {
        let t = self
            .transfers
            .lock()
            .expect("transfers lock")
            .get(id)
            .cloned();
        t.context("no such transfer")?.answer(accept)
    }

    pub fn cancel_transfer(&self, id: &str) -> Result<()> {
        let t = self
            .transfers
            .lock()
            .expect("transfers lock")
            .get(id)
            .cloned();
        t.context("no such transfer")?.cancel.cancel();
        Ok(())
    }

    fn add_transfer(&self, mut info: TransferInfo) -> Result<Arc<Transfer>> {
        let mut map = self.transfers.lock().expect("transfers lock");
        info.id = new_id(|id| map.contains_key(id))?;
        let t = Arc::new(Asking {
            info: Mutex::new(info.clone()),
            answer: Mutex::default(),
            cancel: self.stop.child_token(),
            events: self.events.clone(),
            event: |transfer| Event::TransferUpdated { transfer },
        });
        map.insert(info.id.clone(), t.clone());
        drop(map);
        let _ = self.events.send(Event::TransferUpdated { transfer: info });
        Ok(t)
    }

    fn end_transfer(&self, t: &Transfer, result: Result<Ending>) {
        t.update(|i| match result {
            Ok(Ending::Done(saved)) => {
                i.state = TransferState::Done;
                i.done = i.total;
                i.saved = saved;
                i.message = None;
            }
            Ok(Ending::Cancelled(why)) => {
                i.state = TransferState::Cancelled;
                i.message = Some(why);
            }
            Err(e) => {
                i.state = TransferState::Failed;
                i.message = Some(sentence(&format!("{e:#}")));
            }
        });
        let id = t.info().id;
        self.transfers.lock().expect("transfers lock").remove(&id);
    }

    /// Lists and checksums what is sent and answers with the transfer key. To a contact, it is pushed; otherwise,
    /// or if the contact cannot be reached, it waits, in the background, for the recipient to come with the
    /// transfer key.
    pub async fn send(self: &Arc<Self>, req: SendDirect) -> Result<TransferInfo> {
        util::validate_local_path(&req.path)?;
        let to = req.to.as_deref().map(|id| self.contact(id)).transpose()?;
        let node = self.node().await?;
        // Only the contact it is sent to is let in without a code (`push` trusts it): anyone else who comes
        // with the transfer key, another contact too, is asked for the code, as the files were not meant for them.
        let sender = Sender::prepare(&node, &req.path, &req.include).await?;
        let m = sender.manifest();
        let t = self.add_transfer(TransferInfo {
            id: String::new(),
            direction: Direction::Send,
            name: m.name.clone(),
            path: req.path.clone(),
            transfer_key: Some(sender.transfer_key().to_string()),
            reachable_from_internet: sender.reachable_from_internet(),
            state: TransferState::Waiting,
            code: None,
            files: files(m),
            total: m.total(),
            done: 0,
            message: to
                .as_ref()
                .map(|c| format!("Offering it to {} directly…", c.name)),
            saved: None,
            created_at: now_secs(),
            contact: to.as_ref().map(|c| c.name.clone()),
            show_transfer_key: to.is_none(),
        })?;
        let info = t.info();
        let (this, from_name) = (self.clone(), self.me().name);
        self.tasks.spawn(async move {
            let (tx, rx) = mpsc::unbounded_channel();
            let names = this.names();
            let pump = tokio::spawn(follow_sending(rx, t.clone(), names));
            let ask = t.clone();
            let confirm = move |code: String| {
                let ask = ask.clone();
                async move {
                    ask.ask(|i| {
                        i.state = TransferState::ConfirmCode;
                        i.code = Some(code);
                        i.message = None;
                    })
                    .await
                }
            };
            let sending = async {
                match &to {
                    Some(c) => {
                        let to = PushTo {
                            id: c.id,
                            addrs: c.addrs.clone(),
                            from_name,
                        };
                        match sender.push(to, confirm, tx).await? {
                            true => Ok(Ending::Done(None)),
                            false => Ok(Ending::Cancelled(format!("{} declined it.", c.name))),
                        }
                    }
                    None => sender.run(confirm, tx).await.map(|()| Ending::Done(None)),
                }
            };
            let result = tokio::select! {
                r = sending => r,
                () = t.cancel.cancelled() => Ok(Ending::Cancelled("You cancelled it.".into())),
            };
            let _ = pump.await;
            this.end_transfer(&t, result);
        });
        Ok(info)
    }

    /// Starts connecting to the sender in the transfer key; the transfer goes on in the background.
    pub async fn receive(self: &Arc<Self>, req: ReceiveDirect) -> Result<TransferInfo> {
        let transfer_key: TransferKey = req.transfer_key.parse()?;
        util::validate_local_path(&req.dest)?;
        if !req.dest.is_dir() {
            bail!("{} is not a folder", req.dest.display());
        }
        let node = self.node().await?;
        if transfer_key.sender == node.id() {
            bail!("this is your own transfer key: give it to the recipient");
        }
        let contact = self
            .book()
            .contact(&transfer_key.sender)
            .map(|c| c.name.clone());
        let t = self.add_transfer(TransferInfo {
            id: String::new(),
            direction: Direction::Receive,
            name: String::new(),
            path: req.dest.clone(),
            transfer_key: None,
            reachable_from_internet: node.reachable_from_internet(),
            state: TransferState::Waiting,
            code: None,
            files: Vec::new(),
            total: 0,
            done: 0,
            message: None,
            saved: None,
            created_at: now_secs(),
            contact,
            show_transfer_key: false,
        })?;
        let info = t.info();
        let this = self.clone();
        self.tasks.spawn(async move {
            let (tx, rx) = mpsc::unbounded_channel();
            let pump = tokio::spawn(follow_receiving(rx, t.clone()));
            let ask = t.clone();
            let accept = move |m: Manifest| async move { offered(&ask, &m).await };
            let result = tokio::select! {
                r = quicfiles_secure::receive(node.endpoint(), &transfer_key, &req.dest, accept, tx) => {
                    r.map(|saved| match saved {
                        Some(path) => Ending::Done(Some(path)),
                        None => Ending::Cancelled(if ask_cancelled(&t) {
                            "You cancelled it; nothing was saved.".into()
                        } else {
                            "You declined it; nothing was saved.".into()
                        }),
                    })
                }
                () = t.cancel.cancelled() => Ok(Ending::Cancelled("You cancelled it.".into())),
            };
            let _ = pump.await;
            this.end_transfer(&t, result);
        });
        Ok(info)
    }

    /// Files contacts push, as they come.
    async fn inbox(self: Arc<Self>, mut pushes: mpsc::UnboundedReceiver<IncomingPush>) {
        loop {
            tokio::select! {
                push = pushes.recv() => match push {
                    Some(push) => self.incoming(push),
                    None => return,
                },
                () = self.stop.cancelled() => return,
            }
        }
    }

    fn incoming(self: &Arc<Self>, push: IncomingPush) {
        let Some(name) = self.seen(push.from, push.addrs.clone()) else {
            return;
        };
        let dest = self.me_info().receive_dir;
        let Ok(t) = self.add_transfer(TransferInfo {
            id: String::new(),
            direction: Direction::Receive,
            name: String::new(),
            path: dest.clone(),
            transfer_key: None,
            reachable_from_internet: false,
            state: TransferState::Waiting,
            code: None,
            files: Vec::new(),
            total: 0,
            done: 0,
            message: None,
            saved: None,
            created_at: now_secs(),
            contact: Some(name),
            show_transfer_key: false,
        }) else {
            return;
        };
        let this = self.clone();
        self.tasks.spawn(async move {
            if !offered(&t, &push.manifest).await {
                push.decline().await;
                let why = if ask_cancelled(&t) {
                    "You cancelled it."
                } else {
                    "You declined it."
                };
                this.end_transfer(&t, Ok(Ending::Cancelled(why.into())));
                return;
            }
            let (tx, rx) = mpsc::unbounded_channel();
            let pump = tokio::spawn(follow_receiving(rx, t.clone()));
            let result = tokio::select! {
                r = push.accept(&dest, tx) => r.map(|p| Ending::Done(Some(p))),
                () = t.cancel.cancelled() => Ok(Ending::Cancelled("You cancelled it.".into())),
            };
            let _ = pump.await;
            this.end_transfer(&t, result);
        });
    }

    // MARK: Pairing

    pub fn pairings(&self) -> Vec<PairingInfo> {
        let mut list: Vec<PairingInfo> = self
            .pairings
            .lock()
            .expect("pairings lock")
            .values()
            .map(|p| p.info())
            .collect();
        list.sort_by_key(|p| p.created_at);
        list
    }

    pub fn answer_pairing(&self, id: &str, accept: bool) -> Result<()> {
        let p = self
            .pairings
            .lock()
            .expect("pairings lock")
            .get(id)
            .cloned();
        p.context("no such pairing")?.answer(accept)
    }

    pub fn cancel_pairing(&self, id: &str) -> Result<()> {
        let p = self
            .pairings
            .lock()
            .expect("pairings lock")
            .get(id)
            .cloned();
        p.context("no such pairing")?.cancel.cancel();
        Ok(())
    }

    fn add_pairing(
        &self,
        role: PairingRole,
        invite: Option<String>,
        peer: Option<String>,
    ) -> Result<Arc<Pairing>> {
        let mut map = self.pairings.lock().expect("pairings lock");
        let info = PairingInfo {
            id: new_id(|id| map.contains_key(id))?,
            role,
            state: PairingState::Waiting,
            code: None,
            invite,
            peer,
            message: None,
            created_at: now_secs(),
        };
        let p = Arc::new(Asking {
            info: Mutex::new(info.clone()),
            answer: Mutex::default(),
            cancel: self.stop.child_token(),
            events: self.events.clone(),
            event: |pairing| Event::PairingUpdated { pairing },
        });
        map.insert(info.id.clone(), p.clone());
        drop(map);
        let _ = self.events.send(Event::PairingUpdated { pairing: info });
        Ok(p)
    }

    fn end_pairing(&self, node: &Node, p: &Pairing, result: Result<Option<Paired>>) {
        let outcome = result.map(|paired| paired.map(|paired| self.paired(node, paired)));
        p.update(|i| match outcome {
            Ok(Some((name, saved))) => {
                i.state = PairingState::Done;
                i.message = Some(match saved {
                    Ok(()) => format!("{name} is a contact now."),
                    Err(e) => format!(
                        "{name} is a contact only until QuicFiles restarts: it could not be saved ({e:#})."
                    ),
                });
                i.peer = Some(name);
            }
            Ok(None) => {
                i.state = PairingState::Cancelled;
                i.message = Some("You cancelled it.".into());
            }
            Err(e) => {
                i.state = PairingState::Failed;
                i.message = Some(sentence(&format!("{e:#}")));
            }
        });
        let id = p.info().id;
        self.pairings.lock().expect("pairings lock").remove(&id);
    }

    /// Makes an invite and waits, in the background, for the other side to join with it.
    pub async fn invite(self: &Arc<Self>) -> Result<PairingInfo> {
        let node = self.node().await?;
        let inviting = Inviting::new(&node, &self.me().name)?;
        let p = self.add_pairing(
            PairingRole::Invite,
            Some(inviting.invite().to_string()),
            None,
        )?;
        let info = p.info();
        let this = self.clone();
        self.tasks.spawn(async move {
            let ask = p.clone();
            let confirm = move |code: String, name: String| {
                let ask = ask.clone();
                async move {
                    ask.ask(|i| {
                        i.state = PairingState::ConfirmCode;
                        i.code = Some(code);
                        i.peer = Some(name);
                    })
                    .await
                }
            };
            // Someone turned away, or gone before the welcome: the invite waits on, and shows again.
            let back = p.clone();
            let turned_away = move |why: String| {
                // A cancel also answers no; it ends the pairing, and is not news of someone turned away.
                if back.cancel.is_cancelled() {
                    return;
                }
                back.update(|i| {
                    i.state = PairingState::Waiting;
                    i.code = None;
                    i.peer = None;
                    i.message = Some(format!(
                        "{}. The invite still waits for the other side.",
                        capital(&why)
                    ));
                });
            };
            let result = tokio::select! {
                r = inviting.run(confirm, turned_away) => r.map(Some),
                () = p.cancel.cancelled() => Ok(None),
            };
            this.end_pairing(&node, &p, result);
        });
        Ok(info)
    }

    /// Joins with an invite from the other side, in the background.
    pub async fn join(self: &Arc<Self>, req: JoinPairing) -> Result<PairingInfo> {
        let invite: Invite = req.invite.parse()?;
        let node = self.node().await?;
        if invite.inviter == node.id() {
            bail!("this is your own invite: give it to the other person");
        }
        let p = self.add_pairing(PairingRole::Join, None, Some(invite.name.clone()))?;
        let info = p.info();
        let (this, my_name) = (self.clone(), self.me().name);
        self.tasks.spawn(async move {
            let shown = p.clone();
            let joining = quicfiles_secure::join(&node, &invite, &my_name, move |code| {
                shown.update(|i| {
                    i.state = PairingState::ShowCode;
                    i.code = Some(code);
                });
            });
            let result = tokio::select! {
                r = joining => r.map(Some),
                () = p.cancel.cancelled() => Ok(None),
            };
            this.end_pairing(&node, &p, result);
        });
        Ok(info)
    }
}

/// Whether an offer was turned away by Cancel rather than by Decline: both make [`offered`] false.
fn ask_cancelled(t: &Transfer) -> bool {
    t.cancel.is_cancelled()
}

/// Shows the owner what is offered and waits for the answer.
async fn offered(t: &Transfer, m: &Manifest) -> bool {
    let accepted = t
        .ask(|i| {
            i.state = TransferState::Offered;
            i.name = m.name.clone();
            i.files = files(m);
            i.total = m.total();
            i.message = None;
        })
        .await;
    if accepted {
        t.update(|i| i.state = TransferState::Transferring);
    }
    accepted
}

fn contact_info(c: &Contact) -> ContactInfo {
    ContactInfo {
        id: c.id.to_string(),
        name: c.name.clone(),
        addrs: c.addrs.iter().map(ToString::to_string).collect(),
        paired_at: c.paired_at,
        last_seen: c.last_seen,
    }
}

fn files(m: &Manifest) -> Vec<TransferFile> {
    m.files
        .iter()
        .map(|f| TransferFile {
            path: f.path.clone(),
            size: f.size,
        })
        .collect()
}

fn new_id(taken: impl Fn(&str) -> bool) -> Result<String> {
    loop {
        let id = format!("d{}", random_hex(4)?);
        if !taken(&id) {
            return Ok(id);
        }
    }
}

/// Bytes moved so far, per file, reported at most twice a second with the speed since the last report.
struct Meter {
    per_file: Vec<u64>,
    last_at: Instant,
    last_done: u64,
}

impl Meter {
    fn new() -> Meter {
        Meter {
            per_file: Vec::new(),
            last_at: Instant::now(),
            last_done: 0,
        }
    }

    fn set(&mut self, t: &Transfer, index: usize, offset: u64) {
        if self.per_file.len() <= index {
            self.per_file.resize(index + 1, 0);
        }
        self.per_file[index] = offset;
        let done: u64 = self.per_file.iter().sum();
        let (id, total) = {
            let mut info = t.info.lock().expect("info lock");
            info.done = done;
            (info.id.clone(), info.total)
        };
        let elapsed = self.last_at.elapsed();
        if elapsed >= PROGRESS_EVERY || done == total {
            let speed = (done.saturating_sub(self.last_done) as f64
                / elapsed.as_secs_f64().max(0.001)) as u64;
            self.last_at = Instant::now();
            self.last_done = done;
            let _ = t.events.send(Event::TransferProgress {
                id,
                done,
                total,
                bytes_per_sec: speed,
            });
        }
    }
}

async fn follow_sending(
    mut rx: mpsc::UnboundedReceiver<SendEvent>,
    t: Arc<Transfer>,
    names: HashMap<EndpointId, String>,
) {
    let mut meter = Meter::new();
    let them = t.info().contact.unwrap_or_else(|| "the recipient".into());
    let them_first = capital(&them);
    while let Some(event) = rx.recv().await {
        match event {
            SendEvent::Pushed => t.update(|i| {
                i.message = Some(format!("{them_first} has the list of files and decides whether to take it."));
            }),
            // The apps show the transfer key while it waits; a push that dropped midway waits for it too.
            SendEvent::Unreachable { reason } => t.update_late(|i, asking| {
                i.show_transfer_key = true;
                if !asking {
                    i.state = TransferState::Waiting;
                    i.message = Some(format!(
                        "Could not reach {them} directly ({reason}). Give them the transfer key instead: as a \
                         contact, they need no code."
                    ));
                }
            }),
            SendEvent::Offered { peer, code_checked } => t.update(|i| {
                i.state = TransferState::Transferring;
                // Whoever came with the transfer key may turn out to be a contact.
                if let Some(name) = names.get(&peer) {
                    i.contact = Some(name.clone());
                }
                i.message = Some(match (&i.contact, code_checked) {
                    (_, true) => "The code matched. Sending directly.".into(),
                    (Some(name), false) => format!("{name} took it. Sending directly."),
                    (None, false) => "Sending directly.".into(),
                });
            }),
            SendEvent::Progress { index, offset } => meter.set(&t, index, offset),
            // Both about someone who came earlier: the next one's code may be on screen already.
            SendEvent::Interrupted { reason } => t.update_late(|i, asking| {
                if !asking {
                    i.state = TransferState::Waiting;
                    i.message = Some(format!(
                        "The connection dropped ({reason}). {} can try again to resume.",
                        capital(&them)
                    ));
                }
            }),
            SendEvent::Refused { reason } => t.update_late(|i, asking| {
                if !asking {
                    i.state = TransferState::Waiting;
                    i.code = None;
                    i.message = Some(format!("Refused: {reason}. Still waiting for {them}."));
                }
            }),
            SendEvent::Confirm { .. } => {}
        }
    }
}

async fn follow_receiving(mut rx: mpsc::UnboundedReceiver<ReceiveEvent>, t: Arc<Transfer>) {
    let mut meter = Meter::new();
    while let Some(event) = rx.recv().await {
        match event {
            // Only when the sender asks its owner to confirm the code: always from a stranger, and from a
            // contact too unless the files were sent to this very contact. Without one, the offer follows.
            ReceiveEvent::Code { code } => t.update(|i| {
                i.code = Some(code);
                i.state = TransferState::ShowCode;
            }),
            ReceiveEvent::Progress { index, offset } => meter.set(&t, index, offset),
            ReceiveEvent::Verified { index } => {
                let size = t
                    .info
                    .lock()
                    .expect("info lock")
                    .files
                    .get(index)
                    .map_or(0, |f| f.size);
                meter.set(&t, index, size);
            }
        }
    }
}

/// The name this machine gives itself at first: the computer's name.
fn default_name() -> String {
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output()
    {
        let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !name.is_empty() {
            return name;
        }
    }
    for var in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(name) = std::env::var(var)
            && !name.trim().is_empty()
        {
            return name.trim().to_owned();
        }
    }
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "QuicFiles".into())
}

/// The user's Downloads folder: on Linux the one the desktop names (`~/Téléchargements`, `~/Nedlastinger`, …),
/// elsewhere `Downloads` in the home folder, made if it is missing. Never the temporary folder, which other
/// users can read on Linux and which is emptied now and then; only a service with no home folder at all ends
/// up there.
fn downloads() -> PathBuf {
    let home = if cfg!(windows) {
        std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))
    } else {
        std::env::var_os("HOME")
    };
    let Some(home) = home.map(PathBuf::from) else {
        return std::env::temp_dir();
    };
    if cfg!(target_os = "linux") {
        let config =
            std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
        if let Ok(dirs) = std::fs::read_to_string(config.join("user-dirs.dirs"))
            && let Some(dir) = xdg_download_dir(&dirs, &home)
            && dir.is_dir()
        {
            return dir;
        }
    }
    let dir = home.join("Downloads");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// `XDG_DOWNLOAD_DIR` from the desktop's `user-dirs.dirs`: `"$HOME/…"` (or `"${HOME}/…"`) or an absolute
/// path.
fn xdg_download_dir(dirs: &str, home: &std::path::Path) -> Option<PathBuf> {
    let value = dirs
        .lines()
        .find_map(|line| line.trim().strip_prefix("XDG_DOWNLOAD_DIR="))?
        .trim()
        .trim_matches('"');
    let dir = match value
        .strip_prefix("$HOME")
        .or_else(|| value.strip_prefix("${HOME}"))
    {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None if value.starts_with('/') => PathBuf::from(value),
        None => return None,
    };
    // `$HOME/` alone means no Downloads folder of its own.
    (dir != home).then_some(dir)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn capital(text: &str) -> String {
    let mut s: String = text.chars().take(1).flat_map(char::to_uppercase).collect();
    s.push_str(&text.chars().skip(1).collect::<String>());
    s
}

/// A message as a sentence: a capital first, a full stop last.
fn sentence(text: &str) -> String {
    let mut s = capital(text);
    if !s.ends_with('.') {
        s.push('.');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use quicfiles_core::api::{PairingRole, PairingState};

    fn new_direct(home: &std::path::Path) -> Arc<Direct> {
        let (events, _) = broadcast::channel(64);
        Direct::new(
            home.to_owned(),
            false,
            events,
            CancellationToken::new(),
            TaskTracker::new(),
        )
        .unwrap()
    }

    /// A transfer being sent, as `send` makes it.
    fn sending(contact: Option<&str>) -> Arc<Transfer> {
        let (events, _) = broadcast::channel(64);
        Arc::new(Asking {
            info: Mutex::new(TransferInfo {
                id: "d1".into(),
                direction: Direction::Send,
                name: "Trip".into(),
                path: PathBuf::from("/tmp/Trip"),
                transfer_key: Some("qf1-key".into()),
                reachable_from_internet: false,
                state: TransferState::Waiting,
                code: None,
                files: Vec::new(),
                total: 10,
                done: 0,
                message: None,
                saved: None,
                created_at: 0,
                contact: contact.map(Into::into),
                show_transfer_key: contact.is_none(),
            }),
            answer: Mutex::default(),
            cancel: CancellationToken::new(),
            events,
            event: |transfer| Event::TransferUpdated { transfer },
        })
    }

    /// Waits, a few seconds at most, until `found` finds something.
    async fn until<T>(mut found: impl FnMut() -> Option<T>) -> T {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(it) = found() {
                    return it;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("it never came to pass")
    }

    async fn loopback_node() -> Arc<Node> {
        let listen = Listen {
            loopback: true,
            ..Listen::default()
        };
        Node::bind(quicfiles_secure::SecretKey::generate(), &listen)
            .await
            .unwrap()
            .0
    }

    /// A push to a contact that drops once the files are moving falls back to the transfer key: the app has
    /// to show it, which every app does only while the transfer waits, not while it shows progress.
    #[tokio::test]
    async fn a_push_that_drops_midway_shows_the_transfer_key() {
        let t = sending(Some("Kari"));
        let (tx, rx) = mpsc::unbounded_channel();
        tx.send(SendEvent::Pushed).unwrap();
        tx.send(SendEvent::Offered {
            peer: quicfiles_secure::SecretKey::generate().public(),
            code_checked: false,
        })
        .unwrap();
        tx.send(SendEvent::Progress {
            index: 0,
            offset: 4,
        })
        .unwrap();
        tx.send(SendEvent::Unreachable {
            reason: "the connection was lost".into(),
        })
        .unwrap();
        drop(tx);
        follow_sending(rx, t.clone(), HashMap::new()).await;
        let info = t.info();
        assert_eq!(info.state, TransferState::Waiting);
        assert!(info.show_transfer_key);
        assert!(
            info.message.unwrap().contains("transfer key"),
            "the owner is told to give the transfer key"
        );
    }

    /// A small file can be done within one tick of the clock: its speed is a number still, not an endless one.
    #[test]
    fn a_file_done_in_no_time_has_a_speed() {
        let t = sending(None);
        let mut events = t.events.subscribe();
        let mut meter = Meter::new();
        // Ahead of the clock, so that no time at all has passed.
        meter.last_at = Instant::now() + Duration::from_secs(60);
        meter.set(&t, 0, 10);
        let Ok(Event::TransferProgress { bytes_per_sec, .. }) = events.try_recv() else {
            panic!("no progress was reported");
        };
        assert_eq!(bytes_per_sec, 10_000);
    }

    /// Someone turned away (a stranger with the transfer key whose code did not match) and the next one who
    /// comes: the event about the first must not wipe out the question about the second, or the owner never
    /// sees the code to confirm and the transfer waits for an answer nobody can give.
    #[tokio::test]
    async fn the_end_of_one_visit_does_not_hide_the_next_code() {
        let t = sending(None);
        let (tx, rx) = mpsc::unbounded_channel();
        // The first visitor was refused; the sender went straight on to the next, before the event was read.
        tx.send(SendEvent::Refused {
            reason: "you did not confirm the code, so nothing was sent".into(),
        })
        .unwrap();
        let asking = {
            let t = t.clone();
            tokio::spawn(async move {
                t.ask(|i| {
                    i.state = TransferState::ConfirmCode;
                    i.code = Some("123 456".into());
                    i.message = None;
                })
                .await
            })
        };
        until(|| (t.info().state == TransferState::ConfirmCode).then_some(())).await;
        drop(tx);
        follow_sending(rx, t.clone(), HashMap::new()).await;
        let info = t.info();
        assert_eq!(info.state, TransferState::ConfirmCode);
        assert_eq!(info.code.as_deref(), Some("123 456"));
        t.answer(true).unwrap();
        assert!(asking.await.unwrap());
    }

    /// The inviter who declines a code goes back to waiting with the invite, so the right person can still
    /// join with it, rather than stay on a question that can no longer be answered.
    #[tokio::test]
    async fn a_declined_code_leaves_the_invite_waiting_for_the_right_person() {
        let home = tempfile::tempdir().unwrap();
        let direct = new_direct(home.path());
        *direct.node.lock().await = Some(loopback_node().await);
        let started = direct.invite().await.unwrap();
        let invite: Invite = started.invite.clone().unwrap().parse().unwrap();
        let pairing = || direct.pairings().into_iter().next();

        // Someone else got hold of the invite and joins first; the owner says the code is not the same.
        let mallory = loopback_node().await;
        let mallory_joins = {
            let invite = invite.clone();
            tokio::spawn(async move {
                quicfiles_secure::join(&mallory, &invite, "Mallory's PC", |_| {}).await
            })
        };
        until(|| pairing().filter(|p| p.state == PairingState::ConfirmCode)).await;
        direct.answer_pairing(&started.id, false).unwrap();
        assert!(mallory_joins.await.unwrap().is_err());
        let p = until(|| pairing().filter(|p| p.state == PairingState::Waiting)).await;
        assert_eq!((p.code, p.peer), (None, None));
        assert_eq!(p.invite, started.invite, "the invite is shown again");
        assert!(p.message.is_some(), "the owner is told what happened");

        // The right person joins with the same invite.
        let kari = loopback_node().await;
        let kari_joins = tokio::spawn(async move {
            quicfiles_secure::join(&kari, &invite, "Kari's PC", |_| {}).await
        });
        until(|| {
            pairing().filter(|p| {
                p.state == PairingState::ConfirmCode && p.peer.as_deref() == Some("Kari's PC")
            })
        })
        .await;
        direct.answer_pairing(&started.id, true).unwrap();
        kari_joins.await.unwrap().unwrap();
        until(|| {
            direct
                .contacts()
                .into_iter()
                .find(|c| c.name == "Kari's PC")
        })
        .await;
    }

    /// A contact that could not be saved is gone at the next start: the owner is told so, rather than only that
    /// the other machine is a contact now.
    #[tokio::test]
    async fn a_contact_that_could_not_be_saved_is_told() {
        let home = tempfile::tempdir().unwrap();
        let direct = new_direct(home.path());
        let node = loopback_node().await;
        let end = |name: &str| {
            let mut events = direct.events.subscribe();
            let p = direct.add_pairing(PairingRole::Join, None, None).unwrap();
            let other = Paired {
                id: quicfiles_secure::SecretKey::generate().public(),
                name: name.into(),
                addrs: Vec::new(),
            };
            direct.end_pairing(&node, &p, Ok(Some(other)));
            std::iter::from_fn(|| events.try_recv().ok())
                .find_map(|e| match e {
                    Event::PairingUpdated { pairing } if pairing.state == PairingState::Done => {
                        pairing.message
                    }
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(end("Kari's PC"), "Kari's PC is a contact now.");

        // A folder in the file's place, so that nothing can be saved there.
        std::fs::remove_file(home.path().join("contacts.json")).unwrap();
        std::fs::create_dir(home.path().join("contacts.json")).unwrap();
        let message = end("Studio");
        assert!(message.contains("could not be saved"), "{message}");
        assert_eq!(direct.contacts().len(), 2, "it is a contact until then");
    }

    #[test]
    fn finds_the_download_folder_the_desktop_names() {
        let home = std::path::Path::new("/home/kari");
        let dirs = "# written by xdg-user-dirs-update\nXDG_DESKTOP_DIR=\"$HOME/Bureau\"\n\
                    XDG_DOWNLOAD_DIR=\"$HOME/Téléchargements\"\n";
        assert_eq!(
            xdg_download_dir(dirs, home),
            Some(home.join("Téléchargements"))
        );
        assert_eq!(
            xdg_download_dir("XDG_DOWNLOAD_DIR=\"/data/in\"", home),
            Some(PathBuf::from("/data/in"))
        );
        assert_eq!(
            xdg_download_dir("XDG_DOWNLOAD_DIR=\"${HOME}/In\"", home),
            Some(home.join("In"))
        );
        assert_eq!(xdg_download_dir("XDG_DOWNLOAD_DIR=\"$HOME/\"", home), None);
        assert_eq!(
            xdg_download_dir("XDG_MUSIC_DIR=\"$HOME/Music\"", home),
            None
        );
    }

    /// The port and public address apply only when the node opens again, so they are refused while
    /// anything runs through it, rather than saved and not applied.
    #[tokio::test]
    async fn the_reach_does_not_change_while_a_pairing_waits() {
        let home = tempfile::tempdir().unwrap();
        let (events, _) = broadcast::channel(16);
        let direct = Direct::new(
            home.path().to_owned(),
            false,
            events.clone(),
            CancellationToken::new(),
            TaskTracker::new(),
        )
        .unwrap();
        let me = direct.me_info();
        let pairing = Arc::new(Asking {
            info: Mutex::new(PairingInfo {
                id: "p1".into(),
                role: PairingRole::Invite,
                state: PairingState::Waiting,
                code: None,
                invite: None,
                peer: None,
                message: None,
                created_at: 0,
            }),
            answer: Mutex::default(),
            cancel: CancellationToken::new(),
            events,
            event: |pairing| Event::PairingUpdated { pairing },
        });
        direct.pairings.lock().unwrap().insert("p1".into(), pairing);

        let public = MeInfo {
            public: Some("203.0.113.7".parse().unwrap()),
            receive_dir: home.path().to_owned(),
            ..me.clone()
        };
        assert!(direct.set_me(public).await.is_err());
        assert_eq!(direct.me_info().public, None, "nothing was saved");
        // The name may change meanwhile.
        let renamed = MeInfo {
            name: "Studio".into(),
            receive_dir: home.path().to_owned(),
            ..me
        };
        assert_eq!(direct.set_me(renamed).await.unwrap().name, "Studio");
    }

    /// A new port or public address is in use when the answer comes, which says whether the internet reaches
    /// this machine now; a port that something else holds is an error, and changes nothing.
    #[tokio::test]
    async fn a_new_port_is_in_use_or_refused_at_once() {
        let home = tempfile::tempdir().unwrap();
        let direct = new_direct(home.path());
        direct.book().add(Contact {
            id: quicfiles_secure::SecretKey::generate().public(),
            name: "Kari's PC".into(),
            addrs: Vec::new(),
            paired_at: 0,
            last_seen: 0,
        });
        let free_port = || {
            let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
            (socket.local_addr().unwrap().port(), socket)
        };
        let me = |port, public: Option<&str>| MeInfo {
            port,
            public: public.map(|ip| ip.parse().unwrap()),
            receive_dir: home.path().to_owned(),
            ..direct.me_info()
        };

        let port = free_port().0;
        let saved = direct.set_me(me(port, None)).await.unwrap();
        assert_eq!(
            (saved.port, saved.reachable_from_internet),
            (port, Some(false))
        );
        // The same port, now forwarded in the router.
        let forwarded = direct.set_me(me(port, Some("203.0.113.7"))).await.unwrap();
        assert_eq!(
            (forwarded.port, forwarded.reachable_from_internet),
            (port, Some(true))
        );

        let (taken, _held) = free_port();
        let err = direct
            .set_me(me(taken, Some("203.0.113.7")))
            .await
            .unwrap_err();
        assert!(format!("{err:#}").contains("in use"), "{err:#}");
        until(|| direct.me_info().reachable_from_internet).await;
        assert_eq!(direct.me_info(), forwarded, "nothing changed");
        assert_eq!(
            Book::load(&home.path().join("contacts.json"))
                .unwrap()
                .me
                .unwrap()
                .port,
            port
        );

        // Without a forwarded port, another one serves as well, and the answer names it.
        let other = direct.set_me(me(taken, None)).await.unwrap();
        assert_ne!(other.port, taken);
        assert_eq!(other.reachable_from_internet, Some(false));
    }

    #[tokio::test]
    async fn a_private_address_is_not_taken_as_the_public_one() {
        let home = tempfile::tempdir().unwrap();
        let (events, _) = broadcast::channel(16);
        let direct = Direct::new(
            home.path().to_owned(),
            false,
            events,
            CancellationToken::new(),
            TaskTracker::new(),
        )
        .unwrap();
        for ip in ["192.168.1.20", "10.0.0.1", "127.0.0.1"] {
            let me = MeInfo {
                public: Some(ip.parse().unwrap()),
                receive_dir: home.path().to_owned(),
                ..direct.me_info()
            };
            assert!(direct.set_me(me).await.is_err(), "{ip}");
        }
        assert_eq!(direct.me_info().public, None);

        // One saved by an older version, before this check, does not block a rename.
        let older = Some("192.168.1.20".parse().unwrap());
        direct.book().me.as_mut().unwrap().public = older;
        let renamed = MeInfo {
            name: "Studio".into(),
            receive_dir: home.path().to_owned(),
            ..direct.me_info()
        };
        assert_eq!(direct.set_me(renamed).await.unwrap().public, older);
    }

    #[tokio::test]
    async fn relative_and_parent_dir_paths_are_rejected() {
        let home = tempfile::tempdir().unwrap();
        let (events, _) = broadcast::channel(16);
        let direct = Direct::new(
            home.path().to_owned(),
            false,
            events,
            CancellationToken::new(),
            TaskTracker::new(),
        )
        .unwrap();
        let sender = quicfiles_secure::SecretKey::generate();
        let transfer_key = TransferKey {
            sender: sender.public(),
            addrs: vec!["198.51.100.1:47123".parse().unwrap()],
            token: sender.to_bytes()[..16].try_into().unwrap(),
        }
        .to_string();
        let bad_paths = [
            PathBuf::from("relative/folder"),
            home.path().join(".."),
            home.path().join("sub/../other"),
        ];
        for bad in &bad_paths {
            let me = MeInfo {
                receive_dir: bad.clone(),
                ..direct.me_info()
            };
            assert!(direct.set_me(me).await.is_err(), "{}", bad.display());
            let req = SendDirect {
                path: bad.clone(),
                include: Vec::new(),
                to: None,
            };
            assert!(direct.send(req).await.is_err(), "{}", bad.display());
            let recv = ReceiveDirect {
                transfer_key: transfer_key.clone(),
                dest: bad.clone(),
            };
            let err = direct.receive(recv).await.unwrap_err().to_string();
            assert!(
                err.contains("absolute") || err.contains("'..'"),
                "unexpected error for {}: {err}",
                bad.display()
            );
        }
    }
}
