//! Renaming a contact.

use std::sync::Arc;

use crate::{App, AppWindow};

pub fn wire(ui: &AppWindow, app: &Arc<App>) {
    let this = app.clone();
    ui.on_rename_contact(move |id, name| {
        let (id, name) = (id.to_string(), name.trim().to_owned());
        // A contact always has a name.
        if name.is_empty() {
            return;
        }
        this.act(move |c| async move { c.rename_contact(&id, &name).await.map(drop) });
    });
}

#[cfg(test)]
mod tests {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
    use quicfiles_core::api::{ContactInfo, Event};
    use slint::platform::Key;

    use super::*;
    use crate::{
        PAGE_CONTACTS,
        testing::{button, on_event_loop, press, run_until, shown, window_with_service},
    };

    const RENAMED: &str = r#"{"id":"c1","name":"Studio","addrs":[],"paired_at":1,"last_seen":0}"#;

    fn field(ui: &AppWindow) -> Option<ElementHandle> {
        ElementQuery::from_root(ui)
            .match_descendants()
            .match_accessible_role(AccessibleRole::TextInput)
            .match_predicate(|e| e.accessible_label().as_deref() == Some("New name"))
            .find_first()
    }

    #[test]
    fn a_contact_is_renamed() {
        on_event_loop(|| {
            let rt = tokio::runtime::Runtime::new().unwrap();
            let (ui, app, asked) = window_with_service(&rt, |request| {
                (request == "PATCH /v1/contacts/c1").then(|| RENAMED.to_owned())
            });
            app.apply(Event::ContactsChanged {
                contacts: vec![ContactInfo {
                    id: "c1".into(),
                    name: "Laptop".into(),
                    addrs: Vec::new(),
                    paired_at: 1,
                    last_seen: 0,
                }],
            });
            ui.set_page(PAGE_CONTACTS);
            run_until(|| shown(&ui, "Laptop") == 1);
            let rename = || {
                button(&ui, "Rename…")
                    .unwrap()
                    .invoke_accessible_default_action()
            };

            // The name it has is there to change; Escape leaves it.
            rename();
            assert_eq!(field(&ui).unwrap().accessible_value().unwrap(), "Laptop");
            press(&ui, Key::Escape);
            assert!(field(&ui).is_none());

            // A contact always has a name: spaces change nothing.
            rename();
            field(&ui).unwrap().set_accessible_value("  ");
            asked.lock().unwrap().clear();
            press(&ui, Key::Return);

            rename();
            field(&ui).unwrap().set_accessible_value(" Studio ");
            press(&ui, Key::Return);
            assert!(field(&ui).is_none());
            run_until(|| !asked.lock().unwrap().is_empty());
            let (request, body) = asked.lock().unwrap().remove(0);
            assert_eq!(request, "PATCH /v1/contacts/c1");
            assert_eq!(body, serde_json::json!({ "name": "Studio" }));
            assert!(asked.lock().unwrap().is_empty());
        });
    }
}
