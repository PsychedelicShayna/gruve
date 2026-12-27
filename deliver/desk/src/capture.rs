//! Copies the pixels of one window, and nothing of any other.
//!
//! With a compositor each window is drawn on its own surface, so nothing can hide it. Without
//! one there is only the screen: whatever lies on top of the window would be in the copy, and
//! what is off the screen does not exist. A hole in the window can show something else in both
//! cases. All of that is painted grey instead.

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

/// The raw copy. Turning it into a picture can wait until the series is over.
pub(crate) struct Shot {
    area: Area,
    /// What was copied: the part inside every frame and on the screen.
    copied: Area,
    /// Blue, green, red and an unused byte for each copied pixel.
    colours: Vec<u8>,
    /// Where the copied pixels belong to the window itself.
    own: Vec<Area>,
    covers: Vec<Area>,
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

/// The rectangles that make up a window. Most windows are a single one.
fn find_shape(connection: &RustConnection, root: u32, window: u32) -> Result<Vec<Area>, DeskStop> {
    let corner = find_area(connection, root, window)?;
    let shape = connection
        .shape_get_rectangles(window, SK::BOUNDING)?
        .reply()?;
    Ok(shape
        .rectangles
        .iter()
        .map(|part| Area {
            x: corner.x + i32::from(part.x),
            y: corner.y + i32::from(part.y),
            width: u32::from(part.width),
            height: u32::from(part.height),
        })
        .collect())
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

        covers.extend(find_shape(connection, root, window)?);
    }

    Ok(covers)
}

pub(crate) fn copy_colours(
    connection: &RustConnection,
    window: u32,
    area: Area,
    part: Area,
    held: HeldServer,
) -> Result<Vec<u8>, DeskStop> {
    let answer = connection.get_image(
        ImageFormat::Z_PIXMAP,
        window,
        (part.x - area.x) as i16,
        (part.y - area.y) as i16,
        part.width as u16,
        part.height as u16,
        !0,
    )?;
    // The server works in order: it copies, lets go, and only then do millions of bytes travel.
    drop(held);
    let image = answer.reply()?;

    let is_usual = matches!(image.depth, 24 | 32)
        && image.data.len() == (part.width * part.height * 4) as usize
        && connection.setup().image_byte_order == ImageOrder::LSB_FIRST;
    if !is_usual {
        let why = format!("no pictures of windows with {} bits of colour", image.depth);
        return Err(DeskStop::Failed(why));
    }

    Ok(image.data)
}

/// Copies the window. The server is held until the copy is made, so that nothing can pop up
/// between the look at the other windows and the copy.
pub(crate) fn capture(
    connection: &RustConnection,
    root: u32,
    window: u32,
    held: HeldServer,
) -> Result<Shot, DeskStop> {
    let area = find_area(connection, root, window)?;
    let frames = find_frames(connection, root, window)?;
    let outermost = frames.last().copied().unwrap_or(window);
    let is_composited = has_own_surface(connection, outermost)?;

    // Pixels exist only inside every frame and, without a compositor, on the screen.
    let mut limits = Vec::new();
    for frame in &frames {
        limits.push(find_area(connection, root, *frame)?);
    }
    if !is_composited {
        limits.push(find_area(connection, root, root)?);
    }
    let copied = limits
        .into_iter()
        .try_fold(area, intersect)
        .ok_or_else(|| DeskStop::Failed("the window is off the screen".to_owned()))?;

    let mut own = vec![copied];
    for layer in [window].iter().chain(&frames) {
        let shape = find_shape(connection, root, *layer)?;
        own = own
            .iter()
            .flat_map(|part| shape.iter().filter_map(|other| intersect(*part, *other)))
            .collect();
    }

    let mut covers = Vec::new();
    if !is_composited {
        covers = find_covers(connection, root, outermost)?;
        covers.retain(|cover| intersect(area, *cover).is_some());
    }

    Ok(Shot {
        area,
        copied,
        colours: copy_colours(connection, window, area, copied, held)?,
        own,
        covers,
    })
}

impl Shot {
    /// Whether every pixel of the window is in the picture.
    pub(crate) fn is_complete(&self) -> bool {
        let count = |part: &Area| u64::from(part.width) * u64::from(part.height);
        self.covers.is_empty() && self.own.iter().map(count).sum::<u64>() == count(&self.area)
    }

    fn colour_at(&self, x: i32, y: i32) -> Rgb<u8> {
        let row = (y - self.copied.y) as usize * self.copied.width as usize;
        let start = (row + (x - self.copied.x) as usize) * 4;
        Rgb([
            self.colours[start + 2],
            self.colours[start + 1],
            self.colours[start],
        ])
    }

    #[cfg(test)]
    pub(crate) fn blank(width: u32, height: u32) -> Shot {
        let area = Area {
            x: 0,
            y: 0,
            width,
            height,
        };
        Shot {
            area,
            copied: area,
            colours: vec![0; (width * height * 4) as usize],
            own: vec![area],
            covers: Vec::new(),
        }
    }

    pub(crate) fn develop(&self) -> RgbImage {
        let mut pixels = RgbImage::from_pixel(self.area.width, self.area.height, HIDDEN);
        let mut paint = |part: Area, colour: &dyn Fn(i32, i32) -> Rgb<u8>| {
            for y in part.y..part.y + part.height as i32 {
                for x in part.x..part.x + part.width as i32 {
                    let place = ((x - self.area.x) as u32, (y - self.area.y) as u32);
                    pixels.put_pixel(place.0, place.1, colour(x, y));
                }
            }
        };

        for part in &self.own {
            paint(*part, &|x, y| self.colour_at(x, y));
        }
        for cover in &self.covers {
            if let Some(hidden) = intersect(self.area, *cover) {
                paint(hidden, &|_, _| HIDDEN);
            }
        }
        pixels
    }
}
