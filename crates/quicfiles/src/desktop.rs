//! Desktop conveniences: clipboard, notifications and a QR code. None of them is essential, so failures
//! are reported or ignored, never fatal.

use std::{io::Write, process::Stdio};

use qrcode::{QrCode, render::unicode::Dense1x2};

/// The programs that put text on the clipboard here, first that works wins.
const CLIPBOARD: &[&[&str]] = if cfg!(target_os = "macos") {
    &[&["pbcopy"]]
} else if cfg!(windows) {
    &[&["clip"]]
} else {
    &[
        &["wl-copy"],
        &["xclip", "-selection", "clipboard"],
        &["xsel", "--clipboard", "--input"],
    ]
};

/// Puts `text` on the clipboard.
pub fn copy_to_clipboard(text: &str) -> bool {
    CLIPBOARD.iter().any(|cmd| pipe_to(cmd, text))
}

fn pipe_to(cmd: &[&str], text: &str) -> bool {
    let Ok(mut child) = std::process::Command::new(cmd[0])
        .args(&cmd[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let bytes = if cmd[0] == "clip" {
        clip_bytes(text)
    } else {
        text.as_bytes().to_vec()
    };
    let wrote = child
        .stdin
        .take()
        .is_some_and(|mut stdin| stdin.write_all(&bytes).is_ok());
    // Waited for also when it did not take the text, or it is left behind as a zombie.
    let worked = child.wait().is_ok_and(|s| s.success());
    wrote && worked
}

/// What `clip` reads as Unicode: UTF-16LE after a byte order mark. Plain UTF-8 it reads in the console's
/// code page, which garbles a name like "Møte.pdf".
fn clip_bytes(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    bytes
}

/// Shows a notification. The message goes in as an argument, never as script source, so a file name with
/// quotes in it cannot change the script.
pub fn notify(message: &str) {
    let mut command = if cfg!(target_os = "macos") {
        let mut c = tokio::process::Command::new("osascript");
        c.args([
            "-e",
            "on run argv",
            "-e",
            "display notification (item 1 of argv) with title \"quicfiles\"",
            "-e",
            "end run",
            message,
        ]);
        c
    } else if cfg!(windows) {
        // The terminal says it; Windows has no notification a command line can send without a helper.
        return;
    } else {
        let mut c = tokio::process::Command::new("notify-send");
        c.args(["quicfiles", message]);
        c
    };
    let _ = command.stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// The link as a QR code of half-height blocks, drawn light on dark to suit a dark terminal.
pub fn qr_code(text: &str) -> Option<String> {
    let code = QrCode::new(text.as_bytes()).ok()?;
    Some(
        code.render::<Dense1x2>()
            .dark_color(Dense1x2::Light)
            .light_color(Dense1x2::Dark)
            .build(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_gets_utf16_with_a_byte_order_mark() {
        assert_eq!(clip_bytes("Mø"), [0xFF, 0xFE, b'M', 0, 0xF8, 0]);
    }
}
