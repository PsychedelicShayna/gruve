//! Where things are drawn: the visual bounds of the nodes of a scene, in surface units.
//!
//! A node's `area` is where it reacts to a pointer. That is not what is drawn: the area of a link is a spot in its middle,
//! and that of a donut slice also covers its row in the legend. Whoever asks what can be seen, or what a picture has to
//! contain, needs the bounds from here. Whoever asks what a pointer meets needs `area`.

use std::f32::consts::FRAC_PI_2;

use crate::scene::{Align, Node, Rect, Scene, Shape};
use crate::text::{self, Style};

/// The box around everything a shape draws, relative to its node. A body in space has none: where it is on the screen
/// depends on the camera, which only the page has.
pub fn of_shape(shape: &Shape) -> Option<Rect> {
    match shape {
        Shape::Rect { rect, stroke, width, .. } => Some(rect.grow(stroke.as_ref().map_or(0.0, |_| width / 2.0))),
        // A cubic curve stays inside its points and handles. An arrow head is a few widths long.
        Shape::Curve { points, width, heads, .. } => {
            around(points).map(|rect| rect.grow(if heads.contains(&true) { width * 3.0 } else { width / 2.0 }))
        }
        Shape::Area { points, base, .. } => {
            let level = points.first().map(|[x, _]| Rect::new(*x, *base, 0.0, 0.0));
            around(points).map(|rect| level.map_or(rect, |level| rect.union(&level)))
        }
        Shape::Blob { outlines, .. } => around(outlines.iter().flatten()),
        Shape::Arc { inner, outer, from, sweep, .. } => Some(arc(*inner, *outer, *from, *sweep)),
        Shape::Text { at: [x, y], lines, size, leading, weight, font, align, .. } => {
            let style = Style { font: *font, size: *size, weight: *weight };
            let wide = lines.iter().map(|line| text::width(line, style)).fold(0.0, f32::max);
            let left = if *align == Align::Center { x - wide / 2.0 } else { *x };
            (!lines.is_empty()).then(|| Rect::new(left, *y, wide, lines.len() as f32 * size * leading))
        }
        Shape::Image { rect, .. } => Some(*rect),
        Shape::Solid { .. } | Shape::Tube { .. } => None,
    }
}

fn around<'a>(points: impl IntoIterator<Item = &'a [f32; 2]>) -> Option<Rect> {
    Rect::around(points.into_iter().map(|[x, y]| Rect::new(*x, *y, 0.0, 0.0)))
}

/// A part of a ring around the origin reaches as far as its four corners and as every quarter turn it passes.
fn arc(inner: f32, outer: f32, from: f32, sweep: f32) -> Rect {
    let (start, end) = if sweep < 0.0 { (from + sweep, from) } else { (from, from + sweep) };
    let mut angles = vec![start, end];
    let mut quarter = (start / FRAC_PI_2).ceil();
    // Never more than one turn, whatever the sweep says.
    while quarter * FRAC_PI_2 < end && angles.len() < 6 {
        angles.push(quarter * FRAC_PI_2);
        quarter += 1.0;
    }
    let corners = angles.iter().flat_map(|a| [inner, outer].map(|r| [r * a.cos(), r * a.sin()])).collect::<Vec<_>>();
    around(&corners).unwrap_or_default()
}

/// The box around everything a node draws, on its surface. `None` if it draws nothing flat.
pub fn of_node(node: &Node) -> Option<Rect> {
    let [x, y] = node.at;
    Rect::around(node.shapes.iter().filter_map(of_shape)).map(|r| Rect::new(r.x + x, r.y + y, r.w, r.h))
}

/// The box around all nodes of each thing, by the thing's id, in the order of the scene.
pub fn of_things(scene: &Scene) -> Vec<(&str, Rect)> {
    let mut things: Vec<(&str, Rect)> = Vec::new();
    for node in &scene.nodes {
        let (Some(id), Some(rect)) = (node.thing.as_deref(), of_node(node)) else { continue };
        match things.iter_mut().find(|(other, _)| *other == id) {
            Some((_, all)) => *all = all.union(&rect),
            None => things.push((id, rect)),
        }
    }
    things
}

/// How much of a rectangle lies inside another, from 0 to 1. A line or a point has the area of a hair around it.
pub fn share(of: &Rect, inside: &Rect) -> f32 {
    let of = Rect::new(of.x, of.y, of.w.max(1.0), of.h.max(1.0));
    (common(&of, inside) / (of.w * of.h)).min(1.0)
}

/// How much of a frame a rectangle fills, from 0 to 1. Something large can fill all of a frame that shows little of it.
pub fn cover(of: &Rect, frame: &Rect) -> f32 {
    let area = frame.w * frame.h;
    if area <= 0.0 { 0.0 } else { (common(of, frame) / area).min(1.0) }
}

/// The area two rectangles have in common.
fn common(a: &Rect, b: &Rect) -> f32 {
    let wide = a.right().min(b.right()) - a.x.max(b.x);
    let high = a.bottom().min(b.bottom()) - a.y.max(b.y);
    if wide <= 0.0 || high <= 0.0 { 0.0 } else { wide * high }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::stage::tests::stage;

    fn drawn(edits: serde_json::Value) -> Vec<(String, Rect, Rect)> {
        let stage = stage(edits);
        let surface = stage.current().unwrap();
        let scene = surface.module().paint(surface);
        let area = |id: &str| {
            let nodes = scene.nodes.iter().filter(|node| node.thing.as_deref() == Some(id));
            Rect::around(nodes.map(|n| Rect::new(n.at[0] + n.area.x, n.at[1] + n.area.y, n.area.w, n.area.h))).unwrap()
        };
        of_things(&scene).into_iter().map(|(id, rect)| (id.to_owned(), rect, area(id))).collect()
    }

    #[test]
    fn a_card_is_drawn_where_it_reacts_and_a_link_far_beyond_that() {
        let things = drawn(json!([
            {"op": "open", "surface": "s", "module": "board", "title": "Sign-up"},
            {"kind": "card", "id": "a", "title": "Form", "at": [0, 0]},
            {"kind": "card", "id": "b", "title": "Confirm", "at": [900, 0]},
            {"kind": "link", "id": "l", "from": "a", "to": "b"},
        ]));
        let of = |id: &str| things.iter().find(|(other, ..)| other == id).unwrap();
        let (_, card, area) = of("a");
        assert!(share(card, &area.grow(2.0)) > 0.99 && share(area, &card.grow(2.0)) > 0.99, "{card:?} {area:?}");
        // The link is drawn from one card to the other, and reacts only around its middle.
        let (_, link, area) = of("l");
        assert!(link.w > 500.0, "{link:?}");
        assert!(area.w < link.w / 2.0, "{area:?} {link:?}");
    }

    #[test]
    fn the_slices_of_a_donut_are_one_thing_as_large_as_its_ring() {
        let things = drawn(json!([
            {"op": "open", "surface": "s", "module": "chart", "title": "Budget"},
            {"kind": "series", "id": "d", "as": "donut", "values": {"Rent": 5, "Food": 3, "Fun": 2}},
        ]));
        let [(_, donut, _)] = &things[..] else { panic!("{things:?}") };
        // The ring is whole, so it is as high as it is wide, and the legend stands beside it.
        assert!(donut.h > 100.0 && donut.w > donut.h, "{donut:?}");
    }

    #[test]
    fn an_arc_reaches_as_far_as_the_quarter_turns_it_passes() {
        let near = |rect: Rect, [x, y, w, h]: [f32; 4]| {
            [rect.x - x, rect.y - y, rect.w - w, rect.h - h].iter().all(|d| d.abs() < 0.01)
        };
        // From the right, clockwise to the bottom: the lower right quarter.
        assert!(near(arc(50.0, 100.0, 0.0, FRAC_PI_2), [0.0, 0.0, 100.0, 100.0]));
        // Three quarters pass the bottom and the left on the way to the top.
        assert!(near(arc(50.0, 100.0, 0.0, 3.0 * FRAC_PI_2), [-100.0, -100.0, 200.0, 200.0]));
        // A thin slice to the upper right touches no axis.
        let slice = arc(50.0, 100.0, -0.9, 0.2);
        assert!(slice.x > 25.0 && slice.bottom() < -30.0 && slice.right() < 80.0, "{slice:?}");
    }

    #[test]
    fn what_only_touches_a_frame_covers_none_of_it() {
        let frame = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert_eq!(cover(&Rect::new(100.0, 0.0, 500.0, 500.0), &frame), 0.0);
        assert_eq!(cover(&Rect::new(-500.0, -500.0, 1000.0, 1000.0), &frame), 1.0);
        assert!((cover(&Rect::new(94.0, -500.0, 1000.0, 1000.0), &frame) - 0.06).abs() < 1e-6);
        assert_eq!(cover(&frame, &Rect::new(0.0, 0.0, 0.0, 100.0)), 0.0);
    }

    #[test]
    fn what_is_half_outside_has_half_a_share() {
        let frame = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert_eq!(share(&Rect::new(10.0, 10.0, 20.0, 20.0), &frame), 1.0);
        assert_eq!(share(&Rect::new(90.0, 10.0, 20.0, 20.0), &frame), 0.5);
        assert_eq!(share(&Rect::new(200.0, 10.0, 20.0, 20.0), &frame), 0.0);
        // A level line still counts.
        assert_eq!(share(&Rect::new(50.0, 50.0, 100.0, 0.0), &frame), 0.5);
    }
}
