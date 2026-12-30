//! The window on X11: a panel above everything that takes no clicks and never the focus.

use std::{
    error::Error,
    sync::Arc,
    time::{Duration, Instant},
};

use ab_glyph::FontArc;
use x11rb::{
    NONE,
    connection::Connection,
    errors::ReplyError,
    protocol::{
        ErrorKind, Event,
        randr::{ConnectionExt as _, MonitorInfo, NotifyMask},
        shape::SK,
        xfixes::ConnectionExt as _,
        xproto::{
            AtomEnum, ChangeWindowAttributesAux, ColormapAlloc, ConfigureWindowAux,
            ConnectionExt as _, CreateGCAux, CreateWindowAux, EventMask, Gravity, ImageFormat,
            MapState, PropMode, StackMode, VisualClass, Window, WindowClass,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

use crate::{Frame, paint::Painter, picture::Picture};

/// Between the upper edge of the monitor and the panel, and at least so much below it.
const FROM_TOP: i32 = 48;
/// Compared with the monitor.
const WIDEST_PANEL: f32 = 0.95;
/// The window comes back to the front at most this often.
const RAISE_EVERY: Duration = Duration::from_millis(500);

type Failure = Box<dyn Error + Send + Sync>;

/// A window can close after QueryTree. Only ignore the errors that mean it
/// disappeared. On any other failure we cannot safely keep showing speech.
fn existing<T>(reply: Result<T, ReplyError>) -> Result<Option<T>, Failure> {
    match reply {
        Ok(value) => Ok(Some(value)),
        Err(ReplyError::X11Error(error))
            if matches!(error.error_kind, ErrorKind::Window | ErrorKind::Drawable) =>
        {
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

/// Something frames can be shown on.
pub trait Surface {
    /// Use the primary monitor unless a call explicitly selects another.
    fn place_on(&mut self, requested: Option<&str>) -> Result<(), Failure>;
    fn draw(&mut self, frame: &Frame) -> Result<(), Failure>;
    fn hide(&mut self) -> Result<(), Failure>;
}

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_CLIENT_LIST,
        WM_STATE,
        _NET_WM_NAME,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_NOTIFICATION,
        UTF8_STRING,
    }
}

/// A rectangle on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl Rect {
    fn contains(self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }

    fn overlaps(self, other: Rect) -> bool {
        self.x < other.x + other.width
            && other.x < self.x + self.width
            && self.y < other.y + other.height
            && other.y < self.y + self.height
    }
}

impl From<&MonitorInfo> for Rect {
    fn from(monitor: &MonitorInfo) -> Rect {
        Rect {
            x: monitor.x.into(),
            y: monitor.y.into(),
            width: monitor.width.into(),
            height: monitor.height.into(),
        }
    }
}

fn find_monitors(connection: &RustConnection, root: Window) -> Result<Vec<Rect>, Failure> {
    let found = connection.randr_get_monitors(root, true)?;
    Ok(found.reply()?.monitors.iter().map(Rect::from).collect())
}

fn choose_monitor(monitors: &[(Rect, bool, String)], requested: Option<&str>) -> Option<Rect> {
    let primary = monitors
        .iter()
        .position(|m| m.1)
        .or_else(|| monitors.iter().position(|m| m.0.contains(0, 0)))
        .unwrap_or(0);
    let index = match requested {
        None | Some("primary") => primary,
        Some("secondary") => (0..monitors.len())
            .find(|&i| i != primary)
            .unwrap_or(primary),
        Some(name) => monitors
            .iter()
            .position(|m| m.2.eq_ignore_ascii_case(name))
            .unwrap_or(primary),
    };
    monitors.get(index).map(|m| m.0)
}

/// Whether something shows windows with transparency. The owner of this selection does.
fn find_compositor(connection: &RustConnection, screen: usize) -> Result<bool, Failure> {
    let name = format!("_NET_WM_CM_S{screen}");
    let selection = connection
        .intern_atom(false, name.as_bytes())?
        .reply()?
        .atom;
    let owner = connection.get_selection_owner(selection)?.reply()?.owner;
    Ok(owner != NONE)
}

/// Creates a window with 32 bits per pixel that nothing can click on.
fn create_window(
    connection: &RustConnection,
    screen: usize,
    atoms: &Atoms,
) -> Result<Window, Failure> {
    let screen = &connection.setup().roots[screen];
    let visual = screen
        .allowed_depths
        .iter()
        .filter(|depth| depth.depth == 32)
        .flat_map(|depth| &depth.visuals)
        .find(|visual| visual.class == VisualClass::TRUE_COLOR)
        .ok_or("the X server has no windows with transparency")?
        .visual_id;

    let colormap = connection.generate_id()?;
    connection.create_colormap(ColormapAlloc::NONE, colormap, screen.root, visual)?;

    let window = connection.generate_id()?;
    let options = CreateWindowAux::new()
        .override_redirect(1)
        .border_pixel(0)
        .bit_gravity(Gravity::NORTH_WEST)
        .colormap(colormap)
        .event_mask(EventMask::EXPOSURE | EventMask::VISIBILITY_CHANGE);
    connection.create_window(
        32,
        window,
        screen.root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_OUTPUT,
        visual,
        &options,
    )?;

    let nothing = connection.generate_id()?;
    connection.xfixes_create_region(nothing, &[])?;
    // A window that takes clicks would be worse than none.
    connection
        .xfixes_set_window_shape_region(window, SK::INPUT, 0, 0, nothing)?
        .check()?;
    connection.xfixes_destroy_region(nothing)?;

    let name = b"GRUVE overlay";
    let kinds = [atoms._NET_WM_WINDOW_TYPE_NOTIFICATION];
    let replace = PropMode::REPLACE;
    connection.change_property8(replace, window, atoms._NET_WM_NAME, atoms.UTF8_STRING, name)?;
    let class = b"gruve-overlay\0gruve-overlay\0";
    connection.change_property8(replace, window, AtomEnum::WM_CLASS, AtomEnum::STRING, class)?;
    connection.change_property32(
        replace,
        window,
        atoms._NET_WM_WINDOW_TYPE,
        AtomEnum::ATOM,
        &kinds,
    )?;

    Ok(window)
}

/// The real overlay window. It exists all the time and is mapped only while it shows something.
pub struct X11Window {
    connection: Arc<RustConnection>,
    root: Window,
    window: Window,
    context: u32,
    atoms: Atoms,
    painter: Painter,
    screen: usize,
    monitor: Rect,
    /// Where it is, while it is visible.
    place: Option<Rect>,
    shown: Picture,
    may_be_covered: bool,
    raised_at: Instant,
}

impl X11Window {
    /// `size` is the font size in pixels.
    pub fn open(
        connection: Arc<RustConnection>,
        screen: usize,
        font: FontArc,
        size: f32,
    ) -> Result<X11Window, Failure> {
        connection.xfixes_query_version(5, 0)?.reply()?;
        connection.randr_query_version(1, 5)?.reply()?;

        let atoms = Atoms::new(&connection)?.reply()?;
        let window = create_window(&connection, screen, &atoms)?;
        let context = connection.generate_id()?;
        connection.create_gc(context, window, &CreateGCAux::new().graphics_exposures(0))?;

        let root = &connection.setup().roots[screen];
        let monitor = Rect {
            x: 0,
            y: 0,
            width: root.width_in_pixels.into(),
            height: root.height_in_pixels.into(),
        };
        let root = root.root;
        // Also watch while hidden: the next dictation may begin under a locker.
        let options = ChangeWindowAttributesAux::new()
            .event_mask(EventMask::SUBSTRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE);
        connection
            .change_window_attributes(root, &options)?
            .check()?;
        // A mode change alone can turn a full-screen cover into a smaller window.
        let changes = NotifyMask::SCREEN_CHANGE
            | NotifyMask::OUTPUT_CHANGE
            | NotifyMask::CRTC_CHANGE
            | NotifyMask::RESOURCE_CHANGE;
        connection.randr_select_input(root, changes)?.check()?;
        let painter = Painter::new(font, size);
        connection.flush()?;

        Ok(X11Window {
            connection,
            root,
            window,
            context,
            atoms,
            painter,
            screen,
            monitor,
            place: None,
            shown: Picture::default(),
            may_be_covered: false,
            raised_at: Instant::now(),
        })
    }

    /// How many letters fit side by side on every monitor.
    pub fn count_columns(&self) -> Result<usize, Failure> {
        let monitors = find_monitors(&self.connection, self.root)?.into_iter();
        let narrowest = monitors
            .map(|place| place.width)
            .min()
            .unwrap_or(self.monitor.width);
        Ok(self.painter.count_columns(narrowest as f32 * WIDEST_PANEL))
    }

    /// A tiling manager such as i3 wraps even ordinary applications in
    /// override-redirect frames. The application inside is a managed client.
    fn is_frame(&self, window: Window) -> Result<bool, Failure> {
        // i3 can omit applications that start full-screen from _NET_CLIENT_LIST.
        let Some(tree) = existing(self.connection.query_tree(window)?.reply())? else {
            return Ok(false);
        };
        let state = self.atoms.WM_STATE;
        for child in tree.children {
            let reply = self
                .connection
                .get_property(false, child, state, state, 0, 1)?;
            if existing(reply.reply())?.is_some_and(|property| property.type_ == state) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn cover_may_have_changed(&self, event: &Event) -> bool {
        match event {
            Event::MapNotify(e) => e.window != self.window && e.override_redirect,
            Event::ConfigureNotify(e) => e.window != self.window && e.override_redirect,
            Event::ReparentNotify(e) => e.window != self.window,
            Event::UnmapNotify(e) => e.window != self.window,
            Event::DestroyNotify(e) => e.window != self.window,
            Event::PropertyNotify(e) => e.atom == self.atoms._NET_CLIENT_LIST,
            Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => true,
            _ => false,
        }
    }

    /// Unmanaged windows covering a monitor may be lockers, even below this window.
    pub fn has_screen_cover(&self) -> Result<bool, Failure> {
        let monitors = find_monitors(&self.connection, self.root)?;
        let children = self.connection.query_tree(self.root)?.reply()?.children;
        let mut pending = Vec::new();
        for child in children.into_iter().filter(|id| *id != self.window) {
            pending.push((child, self.connection.get_window_attributes(child)?));
        }
        for (child, reply) in pending {
            let Some(state) = existing(reply.reply())? else {
                continue;
            };
            if state.override_redirect
                && state.map_state == MapState::VIEWABLE
                && state.class == WindowClass::INPUT_OUTPUT
            {
                let Some(size) = existing(self.connection.get_geometry(child)?.reply())? else {
                    continue;
                };
                let left = i32::from(size.x);
                let top = i32::from(size.y);
                if monitors.iter().any(|m| {
                    left <= m.x
                        && top <= m.y
                        && left + i32::from(size.width) >= m.x + m.width
                        && top + i32::from(size.height) >= m.y + m.height
                }) && !self.is_frame(child)?
                {
                    return Ok(true);
                }
            }
        }
        Ok(monitors.is_empty())
    }

    /// Raise relative to a specific managed window. A locker that maps between
    /// the query and the request must stay above both windows.
    fn covering_window(&self, place: Rect) -> Result<Option<Window>, Failure> {
        let windows = self.connection.query_tree(self.root)?.reply()?.children;
        for window in windows
            .into_iter()
            .rev()
            .take_while(|id| *id != self.window)
        {
            let Some(state) = existing(self.connection.get_window_attributes(window)?.reply())?
            else {
                continue;
            };
            if state.map_state != MapState::VIEWABLE || state.class == WindowClass::INPUT_ONLY {
                continue;
            }
            let Some(size) = existing(self.connection.get_geometry(window)?.reply())? else {
                continue;
            };
            let other = Rect {
                x: size.x.into(),
                y: size.y.into(),
                width: size.width.into(),
                height: size.height.into(),
            };
            if place.overlaps(other) && (!state.override_redirect || self.is_frame(window)?) {
                return Ok(Some(window));
            }
        }
        Ok(None)
    }

    /// Takes note of an event of the X server.
    pub fn notice(&mut self, event: &Event) -> Result<(), Failure> {
        let own = self.window;
        match event {
            // More than one can come at once. The last one counts down to 0.
            Event::Expose(exposed) if exposed.window == own && exposed.count == 0 => {
                // What was there is gone, so all of it has to be sent again.
                if let Some(place) = self.place {
                    self.send(place, None)?;
                    self.connection.flush()?;
                }
            }
            Event::VisibilityNotify(_) => self.may_be_covered = true,
            Event::MapNotify(mapped) if mapped.window != own => self.may_be_covered = true,
            Event::ConfigureNotify(moved) if moved.window != own => self.may_be_covered = true,
            _ => {}
        }
        Ok(())
    }

    /// When [`X11Window::stay_on_top`] has something to do.
    pub fn next_raise(&self) -> Option<Instant> {
        let is_needed = self.may_be_covered && self.place.is_some();
        is_needed.then(|| self.raised_at + RAISE_EVERY)
    }

    /// Comes back to the front if another window covers it.
    pub fn stay_on_top(&mut self) -> Result<(), Failure> {
        let is_due = self.next_raise().is_some_and(|due| due <= Instant::now());
        let Some(place) = self.place.filter(|_| is_due) else {
            return Ok(());
        };

        self.may_be_covered = false;
        self.raised_at = Instant::now();
        if let Some(window) = self.covering_window(place)? {
            let front = ConfigureWindowAux::new()
                .sibling(window)
                .stack_mode(StackMode::ABOVE);
            self.connection.configure_window(self.window, &front)?;
            self.connection.flush()?;
        }
        Ok(())
    }

    /// Sends the pixels that differ from `before`, or all of them.
    fn send(&self, place: Rect, before: Option<&Picture>) -> Result<(), Failure> {
        let nothing = Picture::default();
        let Some(area) = self.shown.changed_since(before.unwrap_or(&nothing)) else {
            return Ok(());
        };
        debug_assert_eq!(place.width as usize, self.shown.width);

        self.connection.put_image(
            ImageFormat::Z_PIXMAP,
            self.window,
            self.context,
            area.columns.len() as u16,
            area.rows.len() as u16,
            area.columns.start as i16,
            area.rows.start as i16,
            0,
            32,
            &self.shown.bytes_of(&area),
        )?;
        Ok(())
    }
}

impl Surface for X11Window {
    fn place_on(&mut self, requested: Option<&str>) -> Result<(), Failure> {
        let found = self
            .connection
            .randr_get_monitors(self.root, true)?
            .reply()?;
        let mut choices = Vec::with_capacity(found.monitors.len());
        for entry in &found.monitors {
            let name = if requested.is_some() {
                String::from_utf8_lossy(&self.connection.get_atom_name(entry.name)?.reply()?.name)
                    .into_owned()
            } else {
                String::new()
            };
            choices.push((Rect::from(entry), entry.primary, name));
        }
        if let Some(monitor) = choose_monitor(&choices, requested) {
            self.monitor = monitor;
        }
        Ok(())
    }

    fn draw(&mut self, frame: &Frame) -> Result<(), Failure> {
        if self.place.is_none() {
            // A compositor may have come or gone since the last time.
            let is_transparent = find_compositor(&self.connection, self.screen)?;
            self.painter.set_transparent(is_transparent);
        }

        let highest = (self.monitor.height - 2 * FROM_TOP).max(1);
        let picture = self.painter.paint(frame, highest as usize);
        let width = picture.width as i32;
        let place = Rect {
            x: self.monitor.x + (self.monitor.width - width) / 2,
            y: self.monitor.y + FROM_TOP,
            width,
            height: picture.height as i32,
        };

        if self.place != Some(place) {
            let change = ConfigureWindowAux::new()
                .x(place.x)
                .y(place.y)
                .width(place.width as u32)
                .height(place.height as u32);
            self.connection.configure_window(self.window, &change)?;
        }
        if self.place.is_none() {
            self.may_be_covered = true;
            self.connection.map_window(self.window)?;
        }

        let is_new = self.place.is_none();
        self.place = Some(place);
        let before = std::mem::replace(&mut self.shown, picture);
        self.send(place, (!is_new).then_some(&before))?;
        self.connection.flush()?;
        Ok(())
    }

    fn hide(&mut self) -> Result<(), Failure> {
        if self.place.take().is_some() {
            self.connection.unmap_window(self.window)?;
            self.connection.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_on_primary_and_falls_back_when_a_requested_output_goes_away() {
        let left = Rect {
            x: 0,
            y: 0,
            width: 1280,
            height: 720,
        };
        let right = Rect {
            x: 1280,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let monitors = [(left, false, "HDMI-1".into()), (right, true, "DP-1".into())];
        assert_eq!(choose_monitor(&monitors, None), Some(right));
        assert_eq!(choose_monitor(&monitors, Some("primary")), Some(right));
        assert_eq!(choose_monitor(&monitors, Some("secondary")), Some(left));
        assert_eq!(choose_monitor(&monitors, Some("HDMI-1")), Some(left));
        assert_eq!(choose_monitor(&monitors[1..], Some("HDMI-1")), Some(right));
        assert_eq!(choose_monitor(&[], None), None);
    }

    #[test]
    fn neighbours_do_not_overlap() {
        let left = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let right = Rect {
            x: 1920,
            y: 200,
            width: 1280,
            height: 800,
        };

        assert!(!left.overlaps(right));
        assert!(left.contains(1919, 700) && right.contains(1920, 700));
        assert!(left.overlaps(Rect { x: 1900, ..right }));
    }
}
