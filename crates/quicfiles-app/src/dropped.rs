//! A file or folder dropped on the window goes to the Send page. Slint's own drop area takes only what is dragged
//! inside the app, so this listens to the window's events under it (winit).

use slint::{
    ComponentHandle,
    winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent},
};

use crate::{AppWindow, PAGE_SEND};

pub fn wire(ui: &AppWindow) {
    // Not on Linux: on Wayland winit tells of no file.
    if cfg!(target_os = "linux") {
        return;
    }
    ui.set_takes_drops(true);
    let (weak, mut taken) = (ui.as_weak(), false);
    ui.window().on_winit_window_event(move |_, event| {
        if let Some(ui) = weak.upgrade() {
            follow(&ui, &mut taken, event);
        }
        EventResult::Propagate
    });
}

/// Each file dragged over the window, and then each one dropped, comes as an event of its own. The first of them
/// is taken, as on a Mac.
fn follow(ui: &AppWindow, taken: &mut bool, event: &WindowEvent) {
    match event {
        WindowEvent::HoveredFile(_) => {
            *taken = false;
            ui.set_dropping(true);
        }
        WindowEvent::HoveredFileCancelled => ui.set_dropping(false),
        WindowEvent::DroppedFile(path) => {
            ui.set_dropping(false);
            // While the system's dialog is open, what is chosen there is taken.
            if !std::mem::replace(taken, true) && !ui.get_choosing() {
                ui.invoke_take(path.display().to_string().into());
                ui.set_page(PAGE_SEND);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        FolderState, PAGE_LINKS,
        testing::{on_event_loop, run_until, shown, window_with_service},
    };

    #[test]
    fn what_is_dropped_on_the_window_is_taken_to_be_sent() {
        on_event_loop(|| {
            let rt = tokio::runtime::Runtime::new().unwrap();
            let (ui, _app, _asked) = window_with_service(&rt, |_| None);
            let dir = tempfile::tempdir().unwrap();
            let (first, second) = (dir.path().join("a.pdf"), dir.path().join("b.pdf"));
            std::fs::write(&first, "x").unwrap();
            let path = |p: &std::path::Path| p.display().to_string();
            let mut taken = false;
            let mut on = |event| follow(&ui, &mut taken, &event);

            ui.set_takes_drops(true);
            assert_eq!(shown(&ui, "Drop a file or folder here, or choose one."), 1);
            ui.set_page(PAGE_LINKS);
            on(WindowEvent::HoveredFile(first.clone()));
            assert!(ui.get_dropping());
            on(WindowEvent::HoveredFileCancelled);
            assert!(!ui.get_dropping());
            assert_eq!(
                (ui.get_page(), ui.get_send_path().as_str()),
                (PAGE_LINKS, "")
            );

            // Two at once: the first is taken.
            on(WindowEvent::HoveredFile(first.clone()));
            on(WindowEvent::HoveredFile(second.clone()));
            on(WindowEvent::DroppedFile(first.clone()));
            on(WindowEvent::DroppedFile(second.clone()));
            assert!(!ui.get_dropping());
            assert_eq!(ui.get_page(), PAGE_SEND);
            assert_eq!(ui.get_send_path(), path(&first));

            // The next drop takes its place; a folder shows its files.
            on(WindowEvent::HoveredFile(dir.path().into()));
            on(WindowEvent::DroppedFile(dir.path().into()));
            assert_eq!(ui.get_send_path(), path(dir.path()));
            run_until(|| ui.get_folder().state == FolderState::Ready);

            ui.set_choosing(true);
            on(WindowEvent::HoveredFile(second.clone()));
            on(WindowEvent::DroppedFile(second.clone()));
            on(WindowEvent::Focused(true));
            assert_eq!(ui.get_send_path(), path(dir.path()));
        });
    }
}
