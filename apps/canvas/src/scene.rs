//! The display list: what a module hands to the painter.
//!
//! A module turns its state into nodes made of shapes, and the browser animates from one list to the next by node key.
//! A module therefore never needs its own frontend code.

use serde::Serialize;

use crate::text::{Font, Style};

/// A rectangle in canvas units: left, top, width, height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(into = "[f32; 4]")]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl From<Rect> for [f32; 4] {
    fn from(r: Rect) -> Self {
        [r.x, r.y, r.w, r.h]
    }
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn centered(center: [f32; 2], [w, h]: [f32; 2]) -> Self {
        Self::new(center[0] - w / 2.0, center[1] - h / 2.0, w, h)
    }

    pub fn center(&self) -> [f32; 2] {
        [self.x + self.w / 2.0, self.y + self.h / 2.0]
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn union(&self, other: &Rect) -> Rect {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Rect::new(x, y, self.right().max(other.right()) - x, self.bottom().max(other.bottom()) - y)
    }

    pub fn grow(&self, by: f32) -> Rect {
        Rect::new(self.x - by, self.y - by, self.w + 2.0 * by, self.h + 2.0 * by)
    }

    pub fn overlaps(&self, other: &Rect) -> bool {
        self.x < other.right() && other.x < self.right() && self.y < other.bottom() && other.y < self.bottom()
    }

    pub fn contains(&self, [x, y]: [f32; 2]) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }

    /// The smallest rectangle around all of them, or `None` without any.
    pub fn around(rects: impl IntoIterator<Item = Rect>) -> Option<Rect> {
        rects.into_iter().reduce(|a, b| a.union(&b))
    }
}

/// How a node arrives.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Enter {
    Fade,
    Pop,
    /// Strokes are drawn from start to end.
    Draw,
    /// Grows upwards or downwards out of the node's origin.
    Rise,
    /// Grows sideways out of the node's origin.
    Reach,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    #[default]
    Left,
    Center,
}

/// A colour is a palette name, optionally with a percentage of opacity: `rose`, `ink/60`. The painter resolves it, so
/// a scene looks right in every theme. `rose-ink` is the shade of rose that is readable as text. `#rrggbb` is passed
/// through.
pub type Paint = String;

/// One drawn shape, in coordinates relative to its node.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "shape", rename_all = "lowercase")]
pub enum Shape {
    Rect {
        rect: Rect,
        r: f32,
        #[serde(skip_serializing_if = "Option::is_none")]
        fill: Option<Paint>,
        #[serde(skip_serializing_if = "Option::is_none")]
        stroke: Option<Paint>,
        width: f32,
        /// Lifted off the canvas by a soft shadow.
        lift: bool,
    },
    /// Cubic curves through `points`: a start point, then two handles and an end point for each segment.
    Curve {
        points: Vec<[f32; 2]>,
        stroke: Paint,
        width: f32,
        dashed: bool,
        /// Arrow heads at the start and at the end.
        heads: [bool; 2],
    },
    /// The surface between a curve, given like the points of `Curve`, and a level line. It fades towards that line.
    Area { points: Vec<[f32; 2]>, base: f32, fill: Paint },
    /// Filled outlines, each given like the points of `Curve`. One inside another is a hole.
    Blob { outlines: Vec<Vec<[f32; 2]>>, fill: Paint },
    /// A part of a ring around the node's origin. Angles are in radians, clockwise from the right.
    Arc { inner: f32, outer: f32, from: f32, sweep: f32, fill: Paint },
    /// A body in space, in the coordinates of the scene. Only for scenes that have a `space`.
    Solid {
        form: Form,
        center: [f64; 3],
        /// The box around it.
        size: [f64; 3],
        /// Which way it points: 0 is x, 1 is y and 2 is z.
        axis: usize,
        /// The thickness of a ring, or how wide the top of a cylinder is compared to its bottom.
        detail: f64,
        fill: Paint,
    },
    /// A tube through points in space, smooth where there are more than two.
    Tube { points: Vec<[f64; 3]>, thick: f64, closed: bool, heads: [bool; 2], fill: Paint },
    /// A picture the canvas keeps, by its hash, in a rectangle with round corners.
    Image { asset: String, rect: Rect, r: f32, fit: Fit },
    Text {
        /// The point the first line hangs from: its top, and its left or centre.
        at: [f32; 2],
        lines: Vec<String>,
        size: f32,
        /// Distance between lines, as a multiple of the size.
        leading: f32,
        weight: u16,
        font: Font,
        fill: Paint,
        align: Align,
        /// Painted around the letters so that text stays readable on top of lines.
        #[serde(skip_serializing_if = "Option::is_none")]
        halo: Option<Paint>,
    },
}

/// What happens to a picture in a rectangle of another shape.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// All of it shows, with room left at two sides.
    Contain,
    /// It fills the rectangle, and what sticks out is cut off.
    Cover,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Form {
    Ball,
    Box,
    Cylinder,
    Ring,
}

impl Shape {
    pub fn text(at: [f32; 2], lines: Vec<String>, style: Style, leading: f32, fill: impl Into<Paint>) -> Self {
        Shape::Text {
            at,
            lines,
            size: style.size,
            leading,
            weight: style.weight,
            font: style.font,
            fill: fill.into(),
            align: Align::Left,
            halo: None,
        }
    }

    /// The same text with its lines centred on the point.
    pub fn centered(mut self) -> Self {
        if let Shape::Text { align, .. } = &mut self {
            *align = Align::Center;
        }
        self
    }

    pub fn with_halo(mut self, paint: impl Into<Paint>) -> Self {
        if let Shape::Text { halo, .. } = &mut self {
            *halo = Some(paint.into());
        }
        self
    }
}

/// Something that appears, moves and disappears as one.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Node {
    /// Identifies the node from one scene to the next.
    pub key: String,
    /// The thing this node shows, if a person can point at it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thing: Option<String>,
    /// Which part of the thing this is, in the thing's own words, such as the label of a value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// The thing's call number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub n: Option<u32>,
    /// The node's origin on the surface.
    pub at: [f32; 2],
    /// The area that reacts to a pointer, relative to `at`.
    pub area: Rect,
    /// Reacts where it is drawn, not in all of `area`. For shapes that leave much of it empty.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub traced: bool,
    pub drag: bool,
    pub enter: Enter,
    pub shapes: Vec<Shape>,
}

/// Everything visible on one surface, back to front.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Scene {
    /// What has to be in view.
    pub bounds: Rect,
    /// Whether the background has dots, which make it clear that the surface goes on past its edges.
    pub dots: bool,
    pub nodes: Vec<Node>,
    /// Makes this a scene in three dimensions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space: Option<Space>,
}

/// What a scene in three dimensions needs besides its nodes. x goes right, y up and z towards the viewer.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Space {
    /// The corners of the box around everything.
    pub low: [f64; 3],
    pub high: [f64; 3],
    /// Where to look from at first: the angle around the scene and the one above the floor, in radians.
    pub view: [f32; 2],
    /// Turns by itself.
    pub turn: bool,
    /// For each node, the point its text and number belong to. Those face the viewer and keep their size.
    pub spots: Vec<[f64; 3]>,
}
