//! A link as a QR code, for opening it on a phone.

use qrcode::{Color, EcLevel, QrCode};
use slint::{Image, Rgb8Pixel, SharedPixelBuffer};

/// The white edge a QR code needs to be found, in its own dots.
const EDGE: usize = 4;

/// The code, a pixel for each of its dots, with its edge; an empty picture when `text` does not fit in one.
pub fn image(text: &str) -> Image {
    let Ok(code) = QrCode::with_error_correction_level(text, EcLevel::M) else {
        return Image::default();
    };
    let dots = code.width();
    let width = dots + 2 * EDGE;
    let mut pixels = vec![Rgb8Pixel::new(255, 255, 255); width * width];
    for (i, color) in code.into_colors().into_iter().enumerate() {
        if color == Color::Dark {
            pixels[(i / dots + EDGE) * width + i % dots + EDGE] = Rgb8Pixel::new(0, 0, 0);
        }
    }
    let mut buffer = SharedPixelBuffer::new(width as u32, width as u32);
    buffer.make_mut_slice().copy_from_slice(&pixels);
    Image::from_rgb8(buffer)
}

#[cfg(test)]
mod tests {
    use slint::{ComponentHandle, ModelRc, VecModel};

    use super::*;
    use crate::{LinkRow, PAGE_LINKS, testing::shown, window_tests::window};

    const LINK: &str =
        "https://word-word.example.com/a1b2c3d4#0123456789abcdefghijklmnopqrstuvwxyzABCDEFG";

    #[test]
    fn a_code_is_the_links_and_has_its_edge() {
        let picture = image(LINK).to_rgb8().unwrap();
        let (width, pixels) = (picture.width() as usize, picture.as_slice());
        let code = QrCode::with_error_correction_level(LINK, EcLevel::M).unwrap();
        assert_eq!(width, code.width() + 8);
        for y in 0..width {
            for x in 0..width {
                let inside = (4..width - 4).contains(&x) && (4..width - 4).contains(&y);
                let dark = inside && code[(x.wrapping_sub(4), y.wrapping_sub(4))] == Color::Dark;
                assert_eq!(pixels[y * width + x].r == 0, dark, "{x} {y}");
            }
        }
        assert_eq!(image(&"x".repeat(5000)).size().width, 0);
    }

    #[test]
    fn a_link_has_a_code_to_scan_and_a_curl_command_has_none() {
        let ui = window();
        ui.on_qr(|link| image(&link));
        ui.set_page(PAGE_LINKS);
        let row = |link: String, curl: &str| LinkRow {
            id: "a1".into(),
            link: link.into(),
            curl: curl.into(),
            ..Default::default()
        };
        let show = |row| ui.set_links(ModelRc::new(VecModel::from(vec![row])));
        show(row(LINK.into(), ""));
        assert_eq!(shown(&ui, "QR code of the link"), 1);
        assert_eq!(shown(&ui, "Scan on a phone"), 1);
        show(row("https://203.0.113.7/a1".into(), "curl …"));
        assert_eq!(shown(&ui, "QR code of the link"), 0);
        show(row("x".repeat(5000), ""));
        assert_eq!(shown(&ui, "QR code of the link"), 0);
        assert_eq!(shown(&ui, "Could not draw a QR code for this link."), 1);
        ui.hide().unwrap();
    }
}
