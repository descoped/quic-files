//! Updates for QuicFiles on Windows, the way the Mac app has them: a look for a new release when the app
//! starts and once a day while it runs, Check for Updates… in Settings, and a line across the top when one
//! is ready, with Install and Restart. [Velopack](https://velopack.io) installed QuicFiles for this user (no
//! administrator) and installs the updates; it reads its feed (`releases.win.json`) from this repository's
//! published GitHub releases, so a draft or a prerelease is never offered. Only an update signed with QuicFiles'
//! update key is taken (`signed.rs`).
//!
//! An update replaces the folder the programs run from, and Windows does not let a running program's file
//! be replaced; so the sharing service is stopped first (its links' cloudflared with it), and only when
//! nothing is shared or on its way, as when the window closes. When something is, the update waits for it.
//! The installer's own hooks stop the service too, before an update and before an uninstall.
//!
//! Elsewhere (the Slint app on Linux, or a Windows copy not installed by the installer) nothing is looked
//! for, and Settings says so.

use std::sync::Arc;

use crate::App;

/// Velopack's part of starting: when its installer or updater starts this program to say that QuicFiles was
/// installed, is about to be updated or uninstalled, this does what that needs and exits. It must come
/// first in `main`.
pub fn startup() {
    #[cfg(windows)]
    velopack::VelopackApp::build()
        // A downloaded update is installed when the owner says so, never as the app starts: the service
        // from before may still be sharing.
        .set_auto_apply_on_startup(false)
        .on_before_update_fast_callback(|_| windows::stop_service_for_installer())
        .on_before_uninstall_fast_callback(|_| windows::stop_service_for_installer())
        .run();
}

/// What the updater knows, shared by the window and the runtime.
#[cfg(windows)]
pub struct Updates {
    manager: Option<velopack::UpdateManager>,
    state: std::sync::Mutex<windows::State>,
}

#[cfg(windows)]
impl Updates {
    pub fn new() -> Self {
        Updates {
            manager: windows::manager(),
            state: Default::default(),
        }
    }
}

impl App {
    /// Fills the Updates card in Settings and, in a copy that can update itself, looks for a new release
    /// now and once a day.
    pub(crate) fn start_updates(self: &Arc<Self>) {
        let can_update = self.can_update();
        let _ = self.ui.upgrade_in_event_loop(move |ui| {
            ui.set_app_version(env!("CARGO_PKG_VERSION").into());
            ui.set_can_update(can_update);
            if !can_update {
                ui.set_update_status(
                    if cfg!(windows) {
                        "This copy does not update itself: only QuicFiles installed with its installer does."
                    } else {
                        "This copy does not update itself: download a new version when one comes out."
                    }
                    .into(),
                );
            }
        });
        #[cfg(windows)]
        if can_update {
            self.watch_for_updates();
        }
    }

    fn can_update(&self) -> bool {
        #[cfg(windows)]
        {
            self.updates.manager.is_some()
        }
        #[cfg(not(windows))]
        false
    }
}

#[cfg(windows)]
mod windows {
    //! The Windows half: Velopack's update manager, and stopping the service for it.

    use std::{
        sync::{Arc, atomic::Ordering},
        time::{Duration, SystemTime},
    };

    use anyhow::{Context, Result, bail};
    use quicfiles_client::Client;
    use quicfiles_update::UPDATE_KEY;
    use slint::SharedString;
    use velopack::{
        UpdateCheck, UpdateManager, VelopackAsset,
        locator::{LocationContext, auto_locate_app_manifest},
        sources::GithubSource,
    };

    use crate::{
        App, format,
        signed::{self, Signed},
    };

    /// The releases are read from here: the feed of the latest published ones, no prerelease.
    const REPOSITORY: &str = "https://github.com/descoped/quic-files";
    /// How often a running app looks for a new release.
    const DAILY: Duration = Duration::from_secs(24 * 3600);
    /// The first look waits for the window and the service to come up.
    const FIRST_LOOK: Duration = Duration::from_secs(10);
    /// How often the running app asks itself whether a day has passed; a clock that slept with the computer
    /// would put a day's wait off for as long as it slept.
    const TICK: Duration = Duration::from_secs(3600);
    /// How long the service may take to stop: it ends its links and transfers within 5 seconds.
    const STOP_WAIT: Duration = Duration::from_secs(10);

    #[derive(Default)]
    pub struct State {
        /// A look (and the download after it) is under way.
        looking: bool,
        /// When the last look was made.
        last_look: Option<SystemTime>,
        /// Downloaded and ready to install.
        ready: Option<VelopackAsset>,
        /// The owner chose to install while something was shared or on its way: install once nothing is.
        waiting: bool,
    }

    /// The update manager of an installed copy; none for a copy the installer did not install (a build
    /// run from its folder).
    pub fn manager() -> Option<UpdateManager> {
        // Velopack downloads with rustls, which takes the process's crypto provider when there is one: ring,
        // as everywhere else in QuicFiles.
        // rustls marks ring's provider deprecated (it has no post-quantum key exchange); QuicFiles uses ring
        // on purpose, as the client does.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let source = Signed {
            source: GithubSource::new(REPOSITORY, None, false),
            key: UPDATE_KEY,
        };
        UpdateManager::new(source, None, None).ok()
    }

    /// Refuses a downloaded update that is not signed, and removes it. Velopack itself asks nothing of a
    /// package that is on disk.
    fn check_downloaded(asset: &VelopackAsset) -> Result<()> {
        // As the update manager finds it.
        let packages =
            auto_locate_app_manifest(LocationContext::FromCurrentExe)?.get_packages_dir();
        signed::check_downloaded(UPDATE_KEY, &packages, asset)
    }

    /// Before Velopack replaces or removes the programs: stops a running service, whatever it is doing (the
    /// owner is updating or uninstalling QuicFiles), so that no file is locked. Velopack gives this 15
    /// seconds; the service's own stop takes at most 5.
    pub fn stop_service_for_installer() {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        rt.block_on(async {
            // `false`: never start one only to stop it.
            if let Ok(Some(client)) = Client::connect(false).await {
                let _ = tokio::time::timeout(Duration::from_secs(12), stop_service(&client)).await;
            }
        });
    }

    /// Stops the sharing service, the links it runs (and their cloudflared) with it, and waits for its
    /// process to end, so that its program file can be replaced.
    async fn stop_service(client: &Client) -> Result<()> {
        let pid = client.health().await?.pid;
        client.shutdown().await?;
        let waited = tokio::task::spawn_blocking(move || {
            velopack::process::wait_for_pid_to_exit(pid, Some(STOP_WAIT))
        })
        .await?;
        match waited {
            Ok(velopack::process::WaitResult::WaitTimeout) => {
                bail!("the sharing service did not stop")
            }
            Ok(_) => Ok(()),
            // A process that has already ended cannot be opened: Windows answers "the parameter is
            // incorrect" (ERROR_INVALID_PARAMETER).
            Err(e) if e.raw_os_error() == Some(87) => Ok(()),
            // Anything else (access denied, say): it may still hold its files, so the update does not go on.
            Err(e) => Err(e).context("cannot tell whether the sharing service has stopped"),
        }
    }

    impl App {
        /// The first look soon after start (an update downloaded before is offered at once), then one a day.
        pub(super) fn watch_for_updates(self: &Arc<Self>) {
            if let Some(pending) = self
                .updates
                .manager
                .as_ref()
                .and_then(UpdateManager::get_update_pending_restart)
            {
                let this = self.clone();
                // One refused is gone, and the first look downloads it again.
                self.rt
                    .spawn_blocking(move || match check_downloaded(&pending) {
                        Ok(()) => this.update_ready(pending),
                        Err(e) => this.update_failed(false, &format!("{e:#}")),
                    });
            }
            let this = self.clone();
            self.rt.spawn(async move {
                tokio::time::sleep(FIRST_LOOK).await;
                loop {
                    let due = this
                        .updates
                        .state
                        .lock()
                        .expect("update lock")
                        .last_look
                        .and_then(|at| at.elapsed().ok())
                        .is_none_or(|since| since >= DAILY);
                    if due {
                        this.check_for_updates(false);
                    }
                    tokio::time::sleep(TICK).await;
                }
            });
        }

        /// Looks for a new release and downloads it; `asked` when the owner pressed Check for Updates…, who
        /// then also hears of a failure.
        pub(crate) fn check_for_updates(self: &Arc<Self>, asked: bool) {
            let Some(manager) = self.updates.manager.clone() else {
                return;
            };
            {
                let mut state = self.updates.state.lock().expect("update lock");
                if state.looking {
                    return;
                }
                state.looking = true;
                state.last_look = Some(SystemTime::now());
            }
            let _ = self.ui.upgrade_in_event_loop(|ui| {
                ui.set_update_checking(true);
                ui.set_update_status("Looking for a new version…".into());
            });
            let this = self.clone();
            self.rt.spawn(async move {
                let app = this.clone();
                let found = tokio::task::spawn_blocking(move || fetch(&app, &manager))
                    .await
                    .unwrap_or_else(|e| Err(e.into()));
                this.updates.state.lock().expect("update lock").looking = false;
                let _ = this
                    .ui
                    .upgrade_in_event_loop(|ui| ui.set_update_checking(false));
                match found {
                    Ok(Some(asset)) => this.update_ready(asset),
                    Ok(None) => {
                        let ready = this
                            .updates
                            .state
                            .lock()
                            .expect("update lock")
                            .ready
                            .clone();
                        match ready {
                            Some(asset) => this.update_ready(asset),
                            None => this.update_status("QuicFiles is up to date.".into()),
                        }
                    }
                    Err(e) => this.update_failed(asked, &format!("{e:#}")),
                }
            });
        }

        fn update_failed(self: &Arc<Self>, asked: bool, error: &str) {
            let text = format::sentence(&format!("Could not update QuicFiles: {error}"));
            if asked {
                self.notice(text.clone());
            }
            self.update_status(text);
        }

        fn update_status(&self, text: String) {
            let _ = self
                .ui
                .upgrade_in_event_loop(move |ui| ui.set_update_status(text.into()));
        }

        /// A new version is downloaded: Settings and the line across the top offer it.
        fn update_ready(&self, asset: VelopackAsset) {
            let version = asset.Version.clone();
            self.updates.state.lock().expect("update lock").ready = Some(asset);
            self.update_status(format!("QuicFiles {version} is ready to install."));
            let _ = self.ui.upgrade_in_event_loop(move |ui| {
                // A new version shows again even after Later.
                if ui.get_update_ready() != version.as_str() {
                    ui.set_update_hidden(false);
                }
                ui.set_update_ready(version.into());
            });
        }

        /// Install and Restart: now when nothing is shared or on its way, else once nothing is. It waits
        /// first and then looks: the last share may end between a look and the wait, and its event would
        /// find no update waiting.
        pub(crate) fn install_update(self: &Arc<Self>) {
            self.updates.state.lock().expect("update lock").waiting = true;
            let _ = self
                .ui
                .upgrade_in_event_loop(|ui| ui.set_update_waiting(true));
            self.install_when_idle();
        }

        /// Not Now, to an update waiting for the service: it no longer waits.
        pub(crate) fn dont_wait_for_update(&self) {
            self.updates.state.lock().expect("update lock").waiting = false;
            let _ = self
                .ui
                .upgrade_in_event_loop(|ui| ui.set_update_waiting(false));
        }

        /// After each event, and after the lists are loaded again: an update waiting for the service is
        /// installed once nothing is shared or on its way.
        pub(crate) fn install_when_idle(self: &Arc<Self>) {
            let waiting = self.updates.state.lock().expect("update lock").waiting;
            if waiting && !self.busy() {
                self.install_now();
            }
        }

        /// Stops the service and hands the update to Velopack, which installs it once this window has
        /// closed, and opens QuicFiles again.
        fn install_now(self: &Arc<Self>) {
            if self.updating.swap(true, Ordering::AcqRel) {
                return;
            }
            self.updates.state.lock().expect("update lock").waiting = false;
            let _ = self.ui.upgrade_in_event_loop(|ui| {
                ui.set_update_waiting(false);
                ui.set_update_installing(true);
            });
            self.status("Stopping the sharing service to install the update…");
            let this = self.clone();
            self.rt.spawn(async move {
                match this.hand_over(true).await {
                    Ok(()) => {
                        let _ = slint::invoke_from_event_loop(|| {
                            let _ = slint::quit_event_loop();
                        });
                    }
                    Err(e) => {
                        this.updating.store(false, Ordering::Release);
                        let _ = this
                            .ui
                            .upgrade_in_event_loop(|ui| ui.set_update_installing(false));
                        this.notice(format::sentence(&format!(
                            "Could not install the update: {e:#}"
                        )));
                    }
                }
            });
        }

        /// The window closed: an update the owner chose to install once nothing was busy is installed now,
        /// when nothing is, without opening QuicFiles again. True when it was handed over (the service is
        /// stopped).
        pub(crate) fn install_on_quit(self: &Arc<Self>, rt: &tokio::runtime::Runtime) -> bool {
            let waiting = self.updates.state.lock().expect("update lock").waiting;
            if !waiting || self.busy() || self.updating.swap(true, Ordering::AcqRel) {
                return false;
            }
            rt.block_on(async {
                tokio::time::timeout(Duration::from_secs(20), self.hand_over(false))
                    .await
                    .is_ok_and(|done| done.is_ok())
            })
        }

        /// Stops the service, any that runs, and starts Velopack's updater, which waits for this program to
        /// exit (60 seconds at most), installs the update and, with `restart`, opens QuicFiles again. While
        /// `updating` is set the service is not started again. An update that is not signed stops nothing, and
        /// is not offered again.
        async fn hand_over(self: &Arc<Self>, restart: bool) -> Result<()> {
            let manager = self.updates.manager.clone().context("no update manager")?;
            let asset = self
                .updates
                .state
                .lock()
                .expect("update lock")
                .ready
                .clone()
                .context("no update is downloaded")?;
            let downloaded = asset.clone();
            let checked =
                tokio::task::spawn_blocking(move || check_downloaded(&downloaded)).await?;
            if checked.is_err() {
                self.updates.state.lock().expect("update lock").ready = None;
                let _ = self
                    .ui
                    .upgrade_in_event_loop(|ui| ui.set_update_ready("".into()));
            }
            checked?;
            if let Some(client) = Client::connect(false).await? {
                stop_service(&client).await?;
            }
            self.status("Installing the update…");
            tokio::task::spawn_blocking(move || {
                manager.wait_exit_then_apply_updates(asset, false, restart, Vec::<String>::new())
            })
            .await??;
            Ok(())
        }
    }

    /// Looks for a newer release than this one and downloads it; `None` when this is the newest.
    fn fetch(app: &Arc<App>, manager: &UpdateManager) -> Result<Option<VelopackAsset>> {
        let UpdateCheck::UpdateAvailable(update) = manager.check_for_updates()? else {
            return Ok(None);
        };
        let asset = update.TargetFullRelease.clone();
        let status = SharedString::from(format!("Downloading QuicFiles {}…", asset.Version));
        let _ = app
            .ui
            .upgrade_in_event_loop(move |ui| ui.set_update_status(status));
        // Velopack keeps a package that is on disk already. One that is not signed is removed here, so that it
        // is downloaded, and then checked as it is.
        let _ = check_downloaded(&asset);
        manager.download_updates(&update, None)?;
        Ok(Some(asset))
    }
}
