//! Copies the pixels of one window, and nothing of any other.
//!
//! With a compositor each window is drawn on its own surface, so the copy is complete. Without
//! one there is only the screen: whatever lies on top of the window would be in the copy, and
//! what is off the screen does not exist. Both are painted grey instead.

use std::time::Instant;

use image::{Rgb, RgbImage};
use x11rb::connection::Connection;
use x11rb::protocol::composite::ConnectionExt as _;
use x11rb::protocol::shape::{ConnectionExt as _, SK};
use x11rb::protocol::xproto::{ConnectionExt, ImageFormat, ImageOrder, MapState, WindowClass};
use x11rb::rust_connection::RustConnection;

use crate::aim::find_area;
use crate::server::HeldServer;
use crate::{Area, DeskStop};

const HIDDEN: Rgb<u8> = Rgb([128, 128, 128]);

pub(crate) struct Shot {
    pub(crate) pixels: RgbImage,
    pub(crate) complete: bool,
    pub(crate) taken: Instant,
}

/// The part that two areas share.
fn intersect(one: Area, other: Area) -> Option<Area> {
    let left = one.x.max(other.x);
    let top = one.y.max(other.y);
    let right = (one.x + one.width as i32).min(other.x + other.width as i32);
    let bottom = (one.y + one.height as i32).min(other.y + other.height as i32);

    (left < right && top < bottom).then(|| Area {
        x: left,
        y: top,
        width: (right - left) as u32,
        height: (bottom - top) as u32,
    })
}

/// The windows around `window`, from its parent up to the one that lies directly on the screen.
fn find_frames(connection: &RustConnection, root: u32, window: u32) -> Result<Vec<u32>, DeskStop> {
    let mut frames = Vec::new();
    let mut current = window;

    loop {
        let parent = connection.query_tree(current)?.reply()?.parent;
        if parent == root || parent == 0 {
            return Ok(frames);
        }
        frames.push(parent);
        current = parent;
    }
}

/// Whether a compositor gives this window a surface of its own.
fn has_own_surface(connection: &RustConnection, window: u32) -> Result<bool, DeskStop> {
    let surface = connection.generate_id()?;
    let is_named = connection
        .composite_name_window_pixmap(window, surface)?
        .check()
        .is_ok();
    if is_named {
        connection.free_pixmap(surface)?;
    }
    Ok(is_named)
}

/// The areas of the screen where another window lies on top of `outermost`.
fn find_covers(
    connection: &RustConnection,
    root: u32,
    outermost: u32,
) -> Result<Vec<Area>, DeskStop> {
    let stack = connection.query_tree(root)?.reply()?.children;
    let mut covers = Vec::new();

    for window in stack
        .into_iter()
        .skip_while(|window| *window != outermost)
        .skip(1)
    {
        let attributes = connection.get_window_attributes(window)?.reply()?;
        let is_visible = attributes.map_state == MapState::VIEWABLE
            && attributes.class == WindowClass::INPUT_OUTPUT;
        if !is_visible {
            continue;
        }

        let corner = find_area(connection, root, window)?;
        let shape = connection
            .shape_get_rectangles(window, SK::BOUNDING)?
            .reply()?;
        covers.extend(shape.rectangles.iter().map(|part| Area {
            x: corner.x + i32::from(part.x),
            y: corner.y + i32::from(part.y),
            width: u32::from(part.width),
            height: u32::from(part.height),
        }));
    }

    Ok(covers)
}

fn read_pixels(
    connection: &RustConnection,
    window: u32,
    area: Area,
    part: Area,
) -> Result<RgbImage, DeskStop> {
    let image = connection
        .get_image(
            ImageFormat::Z_PIXMAP,
            window,
            (part.x - area.x) as i16,
            (part.y - area.y) as i16,
            part.width as u16,
            part.height as u16,
            !0,
        )?
        .reply()?;

    let is_usual = matches!(image.depth, 24 | 32)
        && image.data.len() == (part.width * part.height * 4) as usize
        && connection.setup().image_byte_order == ImageOrder::LSB_FIRST;
    if !is_usual {
        let why = format!("no pictures of windows with {} bits of colour", image.depth);
        return Err(DeskStop::Failed(why));
    }

    let colours = image
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| [pixel[2], pixel[1], pixel[0]])
        .collect();
    Ok(RgbImage::from_raw(part.width, part.height, colours).expect("the length was checked"))
}

fn paint_hidden(pixels: &mut RgbImage, area: Area, cover: Area) {
    let Some(hidden) = intersect(area, cover) else {
        return;
    };
    for y in hidden.y - area.y..hidden.y - area.y + hidden.height as i32 {
        for x in hidden.x - area.x..hidden.x - area.x + hidden.width as i32 {
            pixels.put_pixel(x as u32, y as u32, HIDDEN);
        }
    }
}

pub(crate) fn capture(
    connection: &RustConnection,
    root: u32,
    window: u32,
) -> Result<Shot, DeskStop> {
    // Otherwise a message could pop up between the look at the stack and the copy.
    let held = HeldServer::hold(connection)?;
    let taken = Instant::now();
    let area = find_area(connection, root, window)?;
    let frames = find_frames(connection, root, window)?;
    let outermost = frames.last().copied().unwrap_or(window);
    let is_composited = has_own_surface(connection, outermost)?;

    // Pixels exist only inside every frame and, without a compositor, on the screen.
    let mut limits = Vec::new();
    for frame in frames {
        limits.push(find_area(connection, root, frame)?);
    }
    if !is_composited {
        limits.push(find_area(connection, root, root)?);
    }
    let part = limits
        .into_iter()
        .try_fold(area, intersect)
        .ok_or_else(|| DeskStop::Failed("the window is off the screen".to_owned()))?;

    let covers = if is_composited {
        Vec::new()
    } else {
        find_covers(connection, root, outermost)?
    };
    let visible = read_pixels(connection, window, area, part)?;
    drop(held);

    let mut pixels = RgbImage::from_pixel(area.width, area.height, HIDDEN);
    image::imageops::replace(
        &mut pixels,
        &visible,
        i64::from(part.x - area.x),
        i64::from(part.y - area.y),
    );
    for cover in &covers {
        paint_hidden(&mut pixels, area, *cover);
    }

    let is_covered = covers.iter().any(|cover| intersect(area, *cover).is_some());
    Ok(Shot {
        pixels,
        complete: part == area && !is_covered,
        taken,
    })
}
