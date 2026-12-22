//! A link as a QR code, for a phone's camera.

use adw::prelude::*;
use gtk::cairo;
use qrcode::{Color, EcLevel, QrCode};

use super::widgets;

/// The width of one of the code's squares, in pixels: whole ones, so it is drawn sharp.
const SQUARE: i32 = 3;
/// The white edge around a code that readers need, in squares.
const EDGE: i32 = 4;

/// The code of `link` with a line under it.
pub fn code(link: &str) -> gtk::Box {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let Ok(code) = QrCode::with_error_correction_level(link, EcLevel::M) else {
        content.append(&widgets::dim("Could not draw a QR code for this link."));
        return content;
    };
    let width = code.width();
    let size = (i32::try_from(width).unwrap_or_default() + 2 * EDGE) * SQUARE;
    let area = gtk::DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .halign(gtk::Align::Start)
        .accessible_role(gtk::AccessibleRole::Img)
        .build();
    area.update_property(&[gtk::accessible::Property::Label("QR code of the link")]);
    let colors = code.into_colors();
    area.set_draw_func(move |_, cr, _, _| {
        if let Err(e) = draw(cr, &colors, width) {
            eprintln!("The QR code was not drawn: {e}");
        }
    });
    content.append(&area);
    content.append(&widgets::text("Scan on a phone", &["caption", "dim-label"]));
    content
}

/// Black on white in the dark style too: many readers do not take a code the other way round.
fn draw(cr: &cairo::Context, colors: &[Color], width: usize) -> Result<(), cairo::Error> {
    cr.set_antialias(cairo::Antialias::None);
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.paint()?;
    cr.set_source_rgb(0.0, 0.0, 0.0);
    let (square, edge) = (f64::from(SQUARE), f64::from(EDGE));
    for (y, line) in colors.chunks(width).enumerate() {
        for (x, _) in line.iter().enumerate().filter(|(_, c)| **c == Color::Dark) {
            let (x, y) = (x as f64 + edge, y as f64 + edge);
            cr.rectangle(x * square, y * square, square, square);
        }
    }
    cr.fill()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gnome::tests::{init, shown_of, shows};

    const LINK: &str = "https://word-word.example.com/l1#key";

    #[gtk::test]
    fn a_link_has_a_code_with_its_white_edge() {
        init();
        let content = code(LINK);
        assert!(shows(&content, "Scan on a phone"));
        let area = shown_of::<gtk::DrawingArea>(&content)
            .pop()
            .expect("the code");
        let width = QrCode::with_error_correction_level(LINK, EcLevel::M)
            .unwrap()
            .width();
        assert_eq!(area.content_width(), (width as i32 + 8) * 3);
        assert_eq!(area.content_height(), area.content_width());
        // More than any QR code holds.
        let content = code(&"x".repeat(4000));
        assert!(shows(&content, "Could not draw a QR code for this link."));
        assert!(shown_of::<gtk::DrawingArea>(&content).is_empty());
    }

    /// Each square of the code is where it belongs, dark on white, and the edge is white.
    #[test]
    fn the_code_is_drawn_square_by_square() {
        let code = QrCode::with_error_correction_level(LINK, EcLevel::M).unwrap();
        let width = code.width();
        let size = (width as i32 + 2 * EDGE) * SQUARE;
        let mut surface = cairo::ImageSurface::create(cairo::Format::Rgb24, size, size).unwrap();
        let cr = cairo::Context::new(&surface).unwrap();
        draw(&cr, &code.to_colors(), width).unwrap();
        drop(cr);
        let stride = surface.stride() as usize;
        let data = surface.data().unwrap();
        for y in 0..size {
            for x in 0..size {
                let (cx, cy) = (x / SQUARE - EDGE, y / SQUARE - EDGE);
                let inside = |c: i32| (0..width as i32).contains(&c);
                let dark =
                    inside(cx) && inside(cy) && code[(cx as usize, cy as usize)] == Color::Dark;
                let blue = data[y as usize * stride + x as usize * 4];
                assert_eq!(blue, if dark { 0 } else { 255 }, "{x},{y}");
            }
        }
    }
}
