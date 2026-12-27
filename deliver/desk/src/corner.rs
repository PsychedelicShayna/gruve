//! A requested screen corner is different from a picture of a single window.
//! Ask X for just that quadrant on the original monitor. Never write it to disk.

use image::{Rgb, RgbImage};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;

use crate::{
    Aim, Area, DeskStop,
    aim::{self, Atoms},
    capture::copy_colours,
    encode::make_small_jpeg,
    server::HeldServer,
    x11::find_address,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    fn part(self, screen: Area) -> Option<Area> {
        let width = screen.width.div_ceil(2);
        let height = screen.height.div_ceil(2);
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 8_000_000 {
            return None;
        }
        let right = matches!(self, Self::TopRight | Self::BottomRight);
        let bottom = matches!(self, Self::BottomLeft | Self::BottomRight);
        let x = screen.x
            + if right {
                (screen.width - width) as i32
            } else {
                0
            };
        let y = screen.y
            + if bottom {
                (screen.height - height) as i32
            } else {
                0
            };
        i16::try_from(x).ok()?;
        i16::try_from(y).ok()?;
        Some(Area {
            x,
            y,
            width,
            height,
        })
    }
}

/// Copy a quadrant only when the active window still has the expected owner and position.
/// This includes other visible applications in that quadrant. Use only for a screen request.
pub fn screen_corner(display: &str, expected: &Aim, corner: Corner) -> Result<Vec<u8>, DeskStop> {
    // The terminal can enter password mode after the order began. Probe it
    // before grabbing the X server so that procfs I/O never stalls the desktop.
    if expected.asks_password
        || expected.process.is_none()
        || crate::terminal::look_into(expected.process).asks_password
    {
        return Err(DeskStop::Refused(
            "cannot identify a safe active window".into(),
        ));
    }
    let address = find_address(display)
        .ok_or_else(|| DeskStop::Refused("expected a local X11 display".into()))?;
    let (connection, screen) = x11rb::connect(Some(&address))?;
    let root = connection.setup().roots[screen].root;
    let atoms = Atoms::new(&connection)?.reply()?;
    connection.randr_query_version(1, 5)?.reply()?;
    let held = HeldServer::hold(&connection)?;
    if aim::find_window_in_front(&connection, root, &atoms)? != Some(expected.window)
        || aim::find_process(&connection, expected.window)? != expected.process
        || aim::find_area(&connection, root, expected.window)? != expected.area
    {
        return Err(DeskStop::FocusChanged { done: 0 });
    }
    let cx = expected.area.x + (expected.area.width / 2) as i32;
    let cy = expected.area.y + (expected.area.height / 2) as i32;
    let monitors = connection.randr_get_monitors(root, true)?.reply()?;
    let area = monitors
        .monitors
        .iter()
        .map(|m| Area {
            x: m.x.into(),
            y: m.y.into(),
            width: m.width.into(),
            height: m.height.into(),
        })
        .find(|m| {
            (m.x..m.x + m.width as i32).contains(&cx) && (m.y..m.y + m.height as i32).contains(&cy)
        })
        .and_then(|m| corner.part(m))
        .ok_or_else(|| DeskStop::Refused("cannot locate the requested corner".into()))?;
    let origin = Area { x: 0, y: 0, ..area };
    let bgr = copy_colours(&connection, root, origin, area, held)?;
    let pixels = RgbImage::from_fn(area.width, area.height, |x, y| {
        let i = ((y * area.width + x) * 4) as usize;
        Rgb([bgr[i + 2], bgr[i + 1], bgr[i]])
    });
    let (jpeg, _) = make_small_jpeg(&pixels).map_err(|e| DeskStop::Failed(e.to_string()))?;
    Ok(jpeg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_stays_on_the_original_monitor_including_odd_sizes() {
        let screen = Area {
            x: 1280,
            y: 60,
            width: 1001,
            height: 501,
        };
        for (corner, x, y) in [
            (Corner::TopLeft, 1280, 60),
            (Corner::TopRight, 1780, 60),
            (Corner::BottomLeft, 1280, 310),
            (Corner::BottomRight, 1780, 310),
        ] {
            assert_eq!(
                corner.part(screen),
                Some(Area {
                    x,
                    y,
                    width: 501,
                    height: 251
                })
            );
        }
        assert!(Corner::TopLeft.part(Area { width: 0, ..screen }).is_none());
        assert!(
            Corner::TopRight
                .part(Area {
                    width: 65535,
                    ..screen
                })
                .is_none()
        );
    }
}
