//! What a picture shows when something is in the way.

mod private_display;

use gruve_desk::{Desk, Picture};
use image::RgbImage;
use private_display::{PrivateDisplay, TestWindow, run};
use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::{ClipOrdering, Rectangle};

const GREEN: [u8; 3] = [0, 0xc0, 0];
const GREY: [u8; 3] = [128, 128, 128];

fn take_picture(display: &PrivateDisplay) -> (Picture, RgbImage) {
    let picture = run(&mut display.desk(), r#"[{"do":"picture"}]"#)
        .unwrap()
        .remove(0);
    let pixels = image::open(&picture.png).unwrap().to_rgb8();
    assert_eq!(pixels.dimensions(), (picture.width, picture.height));
    assert!(picture.jpeg.len() <= 700_000);
    (picture, pixels)
}

/// A green window with a red one over its corner.
fn cover_a_corner(display: &PrivateDisplay) -> (TestWindow, TestWindow) {
    let window = display.open_window("Page", 0x00c000);
    let area = display.desk().aim().unwrap().area;
    let corner = Rectangle {
        x: area.x as i16,
        y: area.y as i16,
        width: 100,
        height: 50,
    };
    let above = TestWindow::open_above(&display.name, 0xff0000, corner);
    (window, above)
}

/// Gives every window its own surface, as a compositor does.
fn start_compositing(window: &TestWindow) {
    window
        .connection
        .composite_query_version(0, 4)
        .unwrap()
        .reply()
        .unwrap();
    window
        .connection
        .composite_redirect_subwindows(window.root, Redirect::AUTOMATIC)
        .unwrap()
        .check()
        .unwrap();
}

#[test]
fn without_a_compositor_a_covered_part_is_grey() {
    let display = PrivateDisplay::start();
    let _windows = cover_a_corner(&display);

    let (picture, pixels) = take_picture(&display);

    assert!(!picture.complete);
    for (x, y, pixel) in pixels.enumerate_pixels() {
        let expected = if x < 100 && y < 50 { GREY } else { GREEN };
        assert_eq!(pixel.0, expected, "at {x}, {y}");
    }
}

#[test]
fn with_a_compositor_a_covered_window_is_complete() {
    let display = PrivateDisplay::start();
    let (window, _above) = cover_a_corner(&display);
    start_compositing(&window);
    window.paint(0x00c000);

    let (picture, pixels) = take_picture(&display);

    assert!(picture.complete);
    assert!(pixels.pixels().all(|pixel| pixel.0 == GREEN));
}

#[test]
fn a_part_off_the_screen_is_grey_without_a_compositor_only() {
    let display = PrivateDisplay::start();
    let window = display.open_window("Floating", 0x00c000);
    display.arrange("move position -100 px 20 px");
    assert_eq!(display.desk().aim().unwrap().area.x, -100);

    let (picture, pixels) = take_picture(&display);
    assert!(!picture.complete);
    assert_eq!(pixels.get_pixel(99, 10).0, GREY);
    assert_eq!(pixels.get_pixel(100, 10).0, GREEN);

    start_compositing(&window);
    window.paint(0x00c000);
    let (picture, pixels) = take_picture(&display);
    assert!(picture.complete);
    assert!(pixels.pixels().all(|pixel| pixel.0 == GREEN));
}

fn check_that_a_hole_is_grey(is_composited: bool) {
    let display = PrivateDisplay::start();
    let behind = display.open_window("Behind", 0xff0000);
    if is_composited {
        start_compositing(&behind);
    }
    let window = display.open_window("Floating", 0x00c000);
    let hole = Rectangle {
        x: 20,
        y: 30,
        width: 40,
        height: 50,
    };
    let cut = window.connection.shape_rectangles(
        SO::SUBTRACT,
        SK::BOUNDING,
        ClipOrdering::UNSORTED,
        window.id,
        0,
        0,
        &[hole],
    );
    cut.unwrap().check().unwrap();

    let (picture, pixels) = take_picture(&display);

    assert!(!picture.complete);
    for (x, y, pixel) in pixels.enumerate_pixels() {
        let is_hole = (20..60).contains(&x) && (30..80).contains(&y);
        assert_eq!(pixel.0, if is_hole { GREY } else { GREEN }, "at {x}, {y}");
    }
}

#[test]
fn what_shows_through_a_hole_is_grey() {
    check_that_a_hole_is_grey(false);
}

#[test]
fn a_hole_is_grey_with_a_compositor_too() {
    check_that_a_hole_is_grey(true);
}

#[test]
fn pictures_are_private_and_never_overwrite_each_other() {
    use std::os::unix::fs::PermissionsExt;

    let display = PrivateDisplay::start();
    let _window = display.open_window("Page", 0x00c000);

    let (first, _) = take_picture(&display);
    let (second, _) = take_picture(&display);

    assert_ne!(first.png, second.png);
    let mode = std::fs::metadata(&first.png).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}
