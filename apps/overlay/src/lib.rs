//! Shows speech on screen while it is being recognised.
//!
//! While somebody speaks, a line of grey random letters grows. When the words of a piece are
//! known, its letters settle into them from left to right. [`View`] follows the events of a
//! conversation, and [`frame`] draws it at any moment. Neither has a clock, a window or a
//! way to answer: the overlay only watches.

mod captions;
mod edit;
mod frame;
mod lettering;
mod line;
mod matching;
mod motion;
mod paint;
mod picture;
mod status;
mod stream;
mod unknown;
mod view;
mod window;
mod wrap;

pub use edit::{Draft, Editor, follow_edits};
pub use frame::{
    Accent, Frame, GREEN, GREY, Glyph, Ink, Panel, ShownSound, ShownStatus, WHITE, frame,
};
pub use lettering::load_font;
pub use line::VISIBLE_ROWS;
pub use status::{STATUS_SIZE, StatusLine, StatusRow, Tone, part_columns};
pub use stream::{StreamClock, follow};
pub use view::View;
pub use window::{Surface, X11Window};
