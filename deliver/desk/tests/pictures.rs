//! What a picture shows when something is in the way.

mod private_display;

use gruve_desk::{Corner, Desk, Picture, screen_corner};
use image::RgbImage;
use private_display::{PrivateDisplay, TestWindow, run};
use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::{ClipOrdering, Rectangle};

const GREEN: [u8; 3] = [0, 0xc0, 0];
const GREY: [u8; 3] = [128, 128, 128];

#[test]
fn requesting_a_screen_corner_reads_only_that_quadrant_and_checks_focus() {
    let display = PrivateDisplay::start();
    let _page = display.open_window("Page", 0x00c000);
    let aim = display.desk().aim().unwrap();
    let mut markers = Vec::new();
    for (corner, x, y, colour, expected) in [
        (Corner::TopLeft, 0, 0, 0xff0000, [255u8, 0, 0]),
        (Corner::TopRight, 640, 0, 0x0000ff, [0, 0, 255]),
        (Corner::BottomLeft, 0, 400, 0xffff00, [255, 255, 0]),
        (Corner::BottomRight, 640, 400, 0xff00ff, [255, 0, 255]),
    ] {
        let area = Rectangle {
            x: x + 210,
            y: y + 150,
            width: 200,
            height: 100,
        };
        markers.push(TestWindow::open_above(&display.name, colour, area));
        let jpeg = screen_corner(&display.name, &aim, corner).unwrap();
        assert!(jpeg.len() <= 700_000);
        let pixels = image::load_from_memory(&jpeg).unwrap().to_rgb8();
        assert_eq!(pixels.dimensions(), (640, 400));
        let got = pixels.get_pixel(315, 195).0;
        assert!(
            got.iter().zip(expected).all(|(a, b)| a.abs_diff(b) < 6),
            "{corner:?}: {got:?}"
        );
    }
    let mut wrong = aim.clone();
    wrong.process = Some(u32::MAX);
    assert!(screen_corner(&display.name, &wrong, Corner::TopLeft).is_err());
    let _other = display.open_window("Other", 0x123456);
    assert!(screen_corner(&display.name, &aim, Corner::TopLeft).is_err());
}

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
