//! Who may open a link: the people named for it, after a PIN Cloudflare emails them, and the passphrase.

/// Email addresses from what the owner typed: separated by commas, semicolons, spaces or new lines.
pub fn emails(typed: &str) -> Vec<String> {
    typed
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter(|e| !e.is_empty())
        .map(str::to_owned)
        .collect()
}

/// What is wrong with the addresses typed; empty when nothing is.
pub fn problem(typed: &str) -> String {
    let emails = emails(typed);
    if emails.is_empty() {
        return "Add at least one email address.".into();
    }
    emails
        .iter()
        .find(|e| !is_email_like(e))
        .map(|bad| format!("“{bad}” is not an email address."))
        .unwrap_or_default()
}

/// True for "name@example.com" and "*@example.com", as the service takes them.
fn is_email_like(text: &str) -> bool {
    text.split_once('@').is_some_and(|(name, domain)| {
        !name.is_empty()
            && !domain.contains('@')
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
    })
}

/// Who can open a link, in a line.
pub fn line(allow: &[String], passphrase: bool) -> String {
    match (allow, passphrase) {
        ([], false) => "Anyone with the link".into(),
        ([], true) => "Anyone with the link and the passphrase".into(),
        (allow, false) => format!("Only {}, after an emailed PIN", allow.join(", ")),
        (allow, true) => format!(
            "Only {}, after an emailed PIN, and the passphrase",
            allow.join(", ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use slint::ComponentHandle;

    use super::*;
    use crate::{
        SendKind,
        testing::{enabled, run_until, shown, window_with_service},
    };

    #[test]
    fn addresses_are_read_as_typed() {
        assert_eq!(
            emails(" a@example.com,*@example.org;\nb@example.com  "),
            ["a@example.com", "*@example.org", "b@example.com"]
        );
        assert_eq!(problem("a@example.com, *@example.org"), "");
        assert_eq!(problem(" , "), "Add at least one email address.");
        for bad in [
            "a",
            "@example.com",
            "a@example",
            "a@.com",
            "a@example.",
            "a@b@example.com",
        ] {
            assert_eq!(
                problem(&format!("a@example.com {bad}")),
                format!("“{bad}” is not an email address.")
            );
        }
    }

    #[test]
    fn who_can_open_a_link_is_said() {
        let two = ["a@example.com".to_owned(), "*@example.org".to_owned()];
        assert_eq!(line(&[], false), "Anyone with the link");
        assert_eq!(line(&[], true), "Anyone with the link and the passphrase");
        assert_eq!(
            line(&two, false),
            "Only a@example.com, *@example.org, after an emailed PIN"
        );
        assert_eq!(
            line(&two[..1], true),
            "Only a@example.com, after an emailed PIN, and the passphrase"
        );
    }
    /// The addresses reach the service, and nothing is made while one of them is wrong.
    #[test]
    fn a_link_is_made_for_the_people_named_only() {
        crate::testing::on_event_loop(|| {
            let rt = tokio::runtime::Runtime::new().unwrap();
            let (ui, _app, asked) = window_with_service(&rt, |_| None);
            ui.set_send_path("/home/example/report.pdf".into());
            ui.set_only_people(true);
            for wrong in ["", "a@example.com, b"] {
                ui.set_link_emails(wrong.into());
                assert_eq!(enabled(&ui, "Make Link"), Some(false), "{wrong:?}");
                ui.invoke_send();
                assert!(!ui.get_busy(), "{wrong:?}");
            }
            assert_eq!(shown(&ui, "“b” is not an email address."), 1);

            let sent = |kind| {
                ui.set_send_kind(kind);
                asked.lock().unwrap().clear();
                ui.invoke_send();
                let weak = ui.as_weak();
                run_until(move || !weak.unwrap().get_busy());
                asked.lock().unwrap().remove(0)
            };
            ui.set_link_emails("a@example.com, *@example.org".into());
            assert_eq!(enabled(&ui, "Make Link"), Some(true));
            let (request, body) = sent(SendKind::Link);
            assert_eq!(request, "POST /v1/shares");
            assert_eq!(body["allow"], json!(["a@example.com", "*@example.org"]));
            // curl cannot type a PIN: a network link takes no addresses.
            assert_eq!(sent(SendKind::Network).1["allow"], json!([]));
            ui.set_only_people(false);
            assert_eq!(sent(SendKind::Link).1["allow"], json!([]));
        });
    }
}
