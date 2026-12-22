//! Preferences: this computer as its contacts know it, direct connections, and the sharing service.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use adw::prelude::*;
use anyhow::{Context, Result};
use gtk::glib;
use quicfiles_core::api::MeInfo;

use super::{App, widgets};
use crate::format;

/// The rows of Preferences as they read: name, port, public address and folder.
type Typed = (String, String, String, Option<PathBuf>);

pub struct Prefs {
    pub dialog: adw::PreferencesDialog,
    name: adw::EntryRow,
    dir: adw::ActionRow,
    dir_path: RefCell<Option<PathBuf>>,
    reach: adw::ActionRow,
    port: adw::EntryRow,
    public: adw::EntryRow,
    status: adw::ActionRow,
    /// The rows as last filled from the service (empty before that), to tell whether the owner has changed
    /// them.
    shown: RefCell<Typed>,
}

impl Prefs {
    pub fn new(app: &Rc<App>) -> Rc<Prefs> {
        let dialog = adw::PreferencesDialog::builder()
            .title("Preferences")
            .search_enabled(false)
            .build();
        let page = adw::PreferencesPage::builder()
            .title("General")
            .icon_name("preferences-system-symbolic")
            .build();

        let me = adw::PreferencesGroup::builder()
            .title("This Computer")
            .description("As your contacts know it.")
            .build();
        let name = adw::EntryRow::builder().title("Name").build();
        me.add(&name);
        let dir = adw::ActionRow::builder()
            .title("Files from Contacts")
            .subtitle_lines(2)
            .build();
        dir.add_prefix(&gtk::Image::from_icon_name("folder-symbolic"));
        let change = gtk::Button::builder()
            .label("Change…")
            .valign(gtk::Align::Center)
            .build();
        dir.add_suffix(&change);
        me.add(&dir);
        page.add(&me);

        let direct = adw::PreferencesGroup::builder()
            .title("Direct Connections")
            .description(
                "Direct transfers have nobody in between and open no port in your router, so they \
                 work within this network (home, office or company VPN); anything from outside it is \
                 refused. Only if you forward this UDP port in the router yourself and enter your \
                 public IP address can machines elsewhere connect. The port stays the same, so \
                 contacts find you again.",
            )
            .build();
        let reach = adw::ActionRow::builder()
            .title(format::reach(None))
            .title_lines(0)
            .build();
        reach.add_prefix(&gtk::Image::from_icon_name("network-wired-symbolic"));
        direct.add(&reach);
        let port = adw::EntryRow::builder()
            .title("UDP Port")
            .input_purpose(gtk::InputPurpose::Digits)
            .build();
        direct.add(&port);
        let public = adw::EntryRow::builder()
            .title("Public Address (only when you forward the port by hand)")
            .build();
        direct.add(&public);
        page.add(&direct);

        let save = adw::PreferencesGroup::new();
        let (area, save_button, _) = widgets::finish_button("Save");
        save.add(&area);
        page.add(&save);

        let service = adw::PreferencesGroup::builder()
            .title("Sharing Service")
            .description(
                "The part of QuicFiles that keeps your shares going. Closing the window stops it, \
                 unless links run, files are on their way or an invite waits.",
            )
            .build();
        let status = adw::ActionRow::builder()
            .title("Status")
            .subtitle_lines(0)
            .build();
        status.add_css_class("property");
        service.add(&status);
        page.add(&service);

        dialog.add(&page);
        let prefs = Rc::new(Prefs {
            dialog,
            name,
            dir,
            dir_path: RefCell::default(),
            reach,
            port,
            public,
            status,
            shown: RefCell::default(),
        });

        let weak_app = Rc::downgrade(app);
        let weak = Rc::downgrade(&prefs);
        change.connect_clicked(glib::clone!(
            #[strong]
            weak_app,
            #[strong]
            weak,
            move |_| {
                let (Some(app), Some(prefs)) = (weak_app.upgrade(), weak.upgrade()) else {
                    return;
                };
                let weak = Rc::downgrade(&prefs);
                app.choose_then(
                    true,
                    "Choose Where Files from Contacts Go",
                    move |_, chosen| {
                        let Some(prefs) = weak.upgrade() else { return };
                        match chosen {
                            Ok(path) => prefs.set_dir(path),
                            Err(text) => prefs.toast(&text),
                        }
                    },
                );
            }
        ));
        save_button.connect_clicked(move |_| {
            let (Some(app), Some(prefs)) = (weak_app.upgrade(), weak.upgrade()) else {
                return;
            };
            prefs.save(&app);
        });
        prefs
    }

    /// Fills the rows from what the service says.
    pub fn show(&self, me: &MeInfo) {
        self.name.set_text(&me.name);
        self.port.set_text(&me.port.to_string());
        self.public
            .set_text(&me.public.map(|ip| ip.to_string()).unwrap_or_default());
        self.set_dir(me.receive_dir.clone());
        self.set_reach(me.reachable_from_internet);
        self.shown.replace(self.typed());
    }

    /// Fills the rows again, unless the owner has changed one since they were filled.
    pub fn show_unless_edited(&self, me: &MeInfo) {
        let edited = *self.shown.borrow() != self.typed();
        if edited {
            self.set_reach(me.reachable_from_internet);
        } else {
            self.show(me);
        }
    }

    /// The rows as they read now.
    fn typed(&self) -> Typed {
        (
            self.name.text().into(),
            self.port.text().into(),
            self.public.text().into(),
            self.dir_path.borrow().clone(),
        )
    }

    pub fn set_reach(&self, reachable: Option<bool>) {
        self.reach.set_title(&format::reach(reachable));
    }

    pub fn set_status(&self, text: &str) {
        self.status.set_subtitle(&glib::markup_escape_text(text));
    }

    fn set_dir(&self, dir: PathBuf) {
        self.dir
            .set_subtitle(&glib::markup_escape_text(&dir.display().to_string()));
        *self.dir_path.borrow_mut() = Some(dir);
    }

    /// This computer as typed, or what is wrong with it.
    fn read(&self) -> Result<MeInfo> {
        let public = self.public.text();
        Ok(MeInfo {
            name: self.name.text().trim().to_owned(),
            port: self
                .port
                .text()
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|port| *port >= 1024)
                .context("the port is a number from 1024 to 65535")?,
            public: match public.trim() {
                "" => None,
                ip => Some(
                    ip.parse()
                        .context("the public address is not an IP address")?,
                ),
            },
            receive_dir: self
                .dir_path
                .borrow()
                .clone()
                .context("choose the folder for files from contacts first")?,
            reachable_from_internet: None,
        })
    }

    fn save(self: &Rc<Self>, app: &Rc<App>) {
        let me = match self.read() {
            Ok(me) => me,
            Err(e) => return self.toast(&format::sentence(&format!("{e:#}"))),
        };
        let weak = Rc::downgrade(self);
        app.act_then(
            move |c| async move { c.set_me(&me).await },
            move |app, saved| {
                let prefs = weak.upgrade();
                match saved {
                    Ok(saved) => {
                        if let Some(prefs) = &prefs {
                            prefs.show(&saved);
                            prefs.toast("Saved.");
                        }
                        app.set_me(saved);
                    }
                    Err(e) => {
                        let text = format::sentence(&format!("{e:#}"));
                        match prefs {
                            Some(prefs) => prefs.toast(&text),
                            None => app.toast(&text),
                        }
                    }
                }
            },
        );
    }

    fn toast(&self, text: &str) {
        self.dialog
            .add_toast(adw::Toast::new(&glib::markup_escape_text(text)));
    }
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;

    use super::*;
    use crate::gnome::tests::{app, descendants, shown_of, texts, until};

    fn me() -> MeInfo {
        MeInfo {
            name: "Desktop".into(),
            port: 41_641,
            public: None,
            receive_dir: PathBuf::from("/home/example/QuicFiles"),
            reachable_from_internet: Some(false),
        }
    }

    /// The toasts the dialog shows over itself.
    fn toasts(prefs: &Prefs) -> Vec<String> {
        descendants(&prefs.dialog)
            .into_iter()
            .filter(|w| w.type_().name() == "AdwToastWidget")
            .flat_map(|w| texts(&w))
            .collect()
    }

    #[gtk::test]
    fn preferences_show_this_computer_as_the_service_has_it() {
        let app = app();
        let prefs = Prefs::new(&app);
        prefs.show(&me());
        assert_eq!(prefs.name.text(), "Desktop");
        assert_eq!(prefs.port.text(), "41641");
        assert_eq!(prefs.public.text(), "");
        assert_eq!(
            prefs.dir.subtitle().as_deref(),
            Some("/home/example/QuicFiles")
        );
        assert_eq!(prefs.reach.title(), format::reach(Some(false)));
        // Shown as written, whatever it holds.
        prefs.set_status("Connected & <ready>");
        assert_eq!(texts(&prefs.status), ["Status", "Connected & <ready>"]);
        assert_eq!(prefs.read().expect("as shown").name, "Desktop");
        app.ui.window.destroy();
    }

    #[gtk::test]
    fn preferences_take_only_what_the_service_takes() {
        let app = app();
        let prefs = Prefs::new(&app);
        // No folder chosen yet.
        prefs.name.set_text("Desktop");
        prefs.port.set_text("41641");
        let error = |prefs: &Prefs| format!("{:#}", prefs.read().unwrap_err());
        assert_eq!(
            error(&prefs),
            "choose the folder for files from contacts first"
        );
        prefs.set_dir(PathBuf::from("/home/example/QuicFiles"));
        for port in ["80", "65536", "port", ""] {
            prefs.port.set_text(port);
            assert_eq!(
                error(&prefs),
                "the port is a number from 1024 to 65535",
                "{port:?}"
            );
        }
        prefs.port.set_text(" 41641 ");
        prefs.public.set_text("my router");
        assert!(error(&prefs).starts_with("the public address is not an IP address"));
        prefs.public.set_text(" 203.0.113.7 ");
        prefs.name.set_text("  Desktop  ");
        let read = prefs.read().expect("all fine");
        assert_eq!(read.name, "Desktop");
        assert_eq!(read.port, 41_641);
        assert_eq!(read.public, Some("203.0.113.7".parse::<IpAddr>().unwrap()));
        assert_eq!(read.receive_dir, PathBuf::from("/home/example/QuicFiles"));
        app.ui.window.destroy();
    }

    #[gtk::test]
    fn what_the_owner_is_typing_is_kept_when_the_service_answers() {
        let app = app();
        let prefs = Prefs::new(&app);
        prefs.show(&me());
        let renamed = MeInfo {
            name: "Renamed elsewhere".into(),
            reachable_from_internet: Some(true),
            ..me()
        };
        // Untouched: filled again from the service.
        prefs.show_unless_edited(&renamed);
        assert_eq!(prefs.name.text(), "Renamed elsewhere");
        // Being edited: the typing stays, only the reach follows.
        prefs.name.set_text("Typing");
        prefs.show_unless_edited(&MeInfo {
            reachable_from_internet: Some(false),
            ..renamed
        });
        assert_eq!(prefs.name.text(), "Typing");
        assert_eq!(prefs.reach.title(), format::reach(Some(false)));
        app.ui.window.destroy();
    }

    #[gtk::test]
    async fn an_error_of_the_folder_chooser_shows_in_the_dialog() {
        let app = app();
        app.gapp.activate_action("preferences", None);
        let prefs = app.prefs.borrow().clone().expect("open");
        shown_of::<gtk::Button>(&prefs.dir)
            .first()
            .expect("Change…")
            .emit_clicked();
        // No portal here: GTK shows its own chooser. An answer it does not know is an error.
        let chooser = || {
            gtk::Window::list_toplevels()
                .into_iter()
                .find(|w| w.type_().name() == "GtkFileChooserDialog")
        };
        until("the chooser", || chooser().is_some()).await;
        chooser()
            .expect("the chooser")
            .emit_by_name::<()>("response", &[&1]);
        until("the error in the dialog", || {
            toasts(&prefs)
                .iter()
                .any(|t| t.starts_with("Could not choose: "))
        })
        .await;
        app.ui.window.destroy();
    }

    /// Preferences open over the window, filled from the service.
    fn open(app: &Rc<App>) -> Rc<Prefs> {
        let prefs = Prefs::new(app);
        prefs.dialog.present(Some(&app.ui.window));
        prefs.show(&me());
        prefs
    }

    #[gtk::test]
    async fn save_says_what_is_wrong_in_the_dialog() {
        let app = app();
        let prefs = open(&app);
        prefs.port.set_text("80");
        prefs.save(&app);
        until("the port's toast", || {
            toasts(&prefs) == ["The port is a number from 1024 to 65535."]
        })
        .await;
        app.ui.window.destroy();
    }

    #[gtk::test]
    async fn save_says_when_the_service_cannot_take_it() {
        let app = app();
        let prefs = open(&app);
        prefs.save(&app);
        until("the service's toast", || {
            toasts(&prefs) == ["The sharing service is not running yet; try again in a moment."]
        })
        .await;
        app.ui.window.destroy();
    }
}
