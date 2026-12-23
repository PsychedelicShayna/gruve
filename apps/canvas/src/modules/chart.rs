//! Charts: numbers as bars, lines, areas and donuts, laid out so that they can be read from across a room.
//!
//! A series is one thing and its values are a map from label to number, so "make March forty" is one short edit. Every bar,
//! point and slice says which value it is, so a person can also point at it.

use std::collections::{BTreeSet, HashMap};
use std::f32::consts::{FRAC_PI_2, TAU};

use super::{Gesture, Module};
use crate::scene::{Align, Enter, Node, Rect, Scene, Shape};
use crate::schema::{Field, Kind, MAX_VALUES, Type};
use crate::stage::{Surface, Thing};
use crate::text::{self, Style};

const AXIS: Style = Style::body(16.0, 480);
const NAME: Style = Style::body(17.0, 640);
const VALUE: Style = Style::body(17.0, 640);
const NOTE: Style = Style::body(16.0, 500);
const TOTAL: Style = Style::body(38.0, 700);
const LEADING: f32 = 1.35;

/// The plot of an upright chart, in canvas units. A chart with few bars is narrower.
const WIDE: f32 = 1100.0;
const HIGH: f32 = 440.0;
/// How far below a dip of a line its value is written.
const BELOW: f32 = 14.0;
/// The longest bar of a lying chart.
const LONG: f32 = 760.0;
/// Up to this many values are written out. Beyond that, a scale with grid lines is easier to read.
const FEW: usize = 24;
const RADIUS: [f32; 2] = [144.0, 226.0];

/// Colours of series and slices that do not name one, in this order.
const TURNS: &[&str] = &["sky", "amber", "rose", "leaf", "violet", "coral", "teal", "orchid"];

const KINDS: &[Kind] = &[
    Kind {
        name: "series",
        about: "numbers that belong together",
        fields: &[
            Field::new("title", Type::Text),
            Field::new("values", Type::Values)
                .required()
                .about("{label: number}; `set` changes only the labels it names"),
            Field::new("as", Type::Choice(&["bar", "line", "area", "donut"])).about("bar if left out"),
            Field::new("color", Type::Color),
            Field::new("highlight", Type::Texts).about("labels to stand out; the rest fades"),
        ],
    },
    Kind {
        name: "goal",
        about: "a line at one value, such as a target, a limit or an average",
        fields: &[
            Field::new("value", Type::Number).required(),
            Field::new("title", Type::Text),
            Field::new("color", Type::Color),
        ],
    },
    Kind {
        name: "note",
        about: "a remark about one label",
        fields: &[
            Field::new("text", Type::Text).required(),
            Field::new("on", Type::Text).required().about("the label"),
            Field::new("color", Type::Color),
        ],
    },
];

pub struct Chart;

impl Module for Chart {
    fn name(&self) -> &'static str {
        "chart"
    }

    fn purpose(&self) -> &'static str {
        "numbers: comparisons, developments over time, shares of a whole"
    }

    fn kinds(&self) -> &'static [Kind] {
        KINDS
    }

    fn options(&self) -> &'static [Field] {
        const OPTIONS: &[Field] = &[
            Field::new("unit", Type::Text).about("written with every value, such as € or km"),
            Field::new("stack", Type::Choice(&["yes", "no"])).about("bars on top of each other"),
        ];
        OPTIONS
    }

    fn guide(&self) -> &'static str {
        "Bars compare, lines and areas show change over time, a donut shows shares. Bars and lines can share a chart. Say \
         what the numbers mean rather than reading them out, and never invent numbers without saying that they are made up.\n\
         Example: [{\"op\":\"open\",\"surface\":\"sales\",\"module\":\"chart\",\"title\":\"Sales\",\"unit\":\"€\"},\
         {\"kind\":\"series\",\"id\":\"sold\",\"title\":\"Sold\",\"values\":{\"Jan\":120,\"Feb\":180,\"Mar\":90}},\
         {\"kind\":\"goal\",\"id\":\"target\",\"title\":\"Target\",\"value\":150},\
         {\"kind\":\"note\",\"id\":\"why\",\"on\":\"Mar\",\"text\":\"Closed for a week\"}]"
    }

    fn tidies(&self) -> bool {
        false
    }

    fn settle(&self, surface: &mut Surface) -> Result<(), String> {
        let series: Vec<&Thing> = surface.things.iter().filter(|t| t.kind == "series").collect();
        let donuts = series.iter().filter(|t| t.text("as") == "donut").count();
        let axes = series.len() - donuts + surface.things.iter().filter(|t| t.kind == "goal").count();
        if donuts > 0 && axes > 0 {
            return Err(
                "a donut has no axes, so it cannot share a surface with bars, lines or goals; open another".into()
            );
        }
        for thing in &series {
            let values = values(thing);
            // Edits cannot get here with more, but a saved canvas can.
            if values.len() > MAX_VALUES {
                return Err(format!("`values` of `{}` are more than {MAX_VALUES}", thing.id));
            }
            if let Some((label, value)) = values.iter().find(|(_, v)| thing.text("as") == "donut" && *v < 0.0) {
                return Err(format!("`{label}` of donut `{}` is {value}; a share cannot be negative", thing.id));
            }
            if let Some(label) = thing.list("highlight").find(|label| values.iter().all(|(known, _)| known != label)) {
                return Err(format!("`highlight` of `{}` names `{label}`, which has no value there", thing.id));
            }
        }
        let known = labels(&series.iter().map(|t| values(t)).collect::<Vec<_>>());
        for note in surface.things.iter().filter(|t| t.kind == "note") {
            if !known.contains(&note.text("on")) {
                let known = known.join("`, `");
                return Err(format!("note `{}` is about `{}`; the labels are `{known}`", note.id, note.text("on")));
            }
        }
        Ok(())
    }

    fn paint(&self, surface: &Surface) -> Scene {
        let nodes = if surface.things.iter().any(|t| t.text("as") == "donut") {
            donuts(surface)
        } else {
            Plot::new(surface).map_or_else(|| nothing_yet(surface), |plot| plot.paint())
        };
        // The value of a bar stands beside its area.
        let texts = nodes.iter().flat_map(|n| n.shapes.iter().filter_map(text_area).map(|area| moved(area, n.at)));
        let bounds = Rect::around(nodes.iter().map(|n| moved(n.area, n.at)).chain(texts)).unwrap_or_default();
        Scene { bounds, dots: false, nodes, space: None }
    }

    fn gesture(&self, _surface: &Surface, _id: &str, _gesture: Gesture) -> Vec<serde_json::Value> {
        // Everything has its place because of its value.
        vec![]
    }
}

fn values(thing: &Thing) -> Vec<(&str, f64)> {
    let map = thing.props.get("values").and_then(|v| v.as_object());
    map.into_iter().flatten().filter_map(|(label, v)| Some((label.as_str(), v.as_f64()?))).collect()
}

/// Every label once, in an order that suits all series: one that lacks February does not put it after March. Where they
/// leave it open or contradict each other, the label that appears first comes first.
fn labels<'a>(series: &[Vec<(&'a str, f64)>]) -> Vec<&'a str> {
    let mut all: Vec<&str> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    for (label, _) in series.iter().flatten() {
        index.entry(label).or_insert_with(|| {
            all.push(label);
            all.len() - 1
        });
    }
    if series.iter().all(|values| numbers(values.iter().map(|(label, _)| *label)).is_some())
        && let Some(mut sorted) = all.iter().map(|l| Some((number(l)?, *l))).collect::<Option<Vec<_>>>()
    {
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        return sorted.into_iter().map(|(_, label)| label).collect();
    }
    // Which labels come right after each one, and how many still have to come before it.
    let mut after = vec![Vec::new(); all.len()];
    let mut waits = vec![0; all.len()];
    for pair in series.iter().flat_map(|values| values.windows(2)) {
        let [a, b] = [index[pair[0].0], index[pair[1].0]];
        after[a].push(b);
        waits[b] += 1;
    }
    let mut ready: BTreeSet<usize> = (0..all.len()).filter(|i| waits[*i] == 0).collect();
    let mut left: BTreeSet<usize> = (0..all.len()).collect();
    let mut sorted = Vec::new();
    while let Some(next) = ready.pop_first().or_else(|| left.first().copied()) {
        if !left.remove(&next) {
            continue;
        }
        sorted.push(all[next]);
        for &b in &after[next] {
            waits[b] -= 1;
            if waits[b] == 0 {
                ready.insert(b);
            }
        }
    }
    sorted
}

fn number(label: &str) -> Option<f64> {
    label.trim().parse().ok().filter(|v: &f64| v.is_finite())
}

/// Labels as numbers, if that is what all of them are and they rise.
fn numbers<'a>(labels: impl Iterator<Item = &'a str>) -> Option<Vec<f64>> {
    labels.map(number).collect::<Option<Vec<_>>>().filter(|n| n.is_sorted_by(|a, b| a < b))
}

/// One series, ready to be painted.
struct Series<'a> {
    thing: &'a Thing,
    values: Vec<(&'a str, f64)>,
    /// The same for every label of the plot.
    row: Vec<Option<f64>>,
    color: String,
}

impl Series<'_> {
    fn is_bar(&self) -> bool {
        !matches!(self.thing.text("as"), "line" | "area")
    }

    fn stands_out(&self, label: &str) -> bool {
        self.thing.list("highlight").any(|l| l == label)
    }

    /// The colour of one value, which is faded if others are to stand out.
    fn paint(&self, label: &str) -> String {
        faded(self.thing, label, &self.color)
    }
}

fn faded(thing: &Thing, label: &str, color: &str) -> String {
    let mut chosen = thing.list("highlight").peekable();
    if chosen.peek().is_none() || chosen.any(|l| l == label) { color.to_owned() } else { format!("{color}/32") }
}

fn series(surface: &Surface) -> Vec<Series<'_>> {
    let things: Vec<&Thing> = surface.things.iter().filter(|t| t.kind == "series").collect();
    let mut free = TURNS.iter().filter(|c| things.iter().all(|t| t.text("color") != **c)).cycle();
    let ready = things.iter().map(|&thing| {
        let color = match thing.text("color") {
            "" => (*free.next().unwrap_or(&"ink")).to_owned(),
            color => color.to_owned(),
        };
        Series { thing, values: values(thing), row: vec![], color }
    });
    ready.collect()
}

/// The shade of a colour for text and thin lines.
fn ink(color: &str) -> String {
    if color == "ink" || color.starts_with('#') { color.to_owned() } else { format!("{color}-ink") }
}

/// A chart with axes: everything but donuts.
struct Plot<'a> {
    series: Vec<Series<'a>>,
    goals: Vec<&'a Thing>,
    notes: Vec<&'a Thing>,
    labels: Vec<&'a str>,
    unit: &'a str,
    stacked: bool,
    /// Bars lie down, because their labels are too long to stand side by side.
    lying: bool,
    /// Every value is written next to its bar or point, so there is no scale.
    written: bool,
    /// The values at the two ends of the scale, and the distance between grid lines.
    low: f64,
    high: f64,
    step: f64,
    /// How exactly values and the scale are written.
    values: Digits,
    ticks: Digits,
    /// The plot: along the labels, and along the values.
    length: f32,
    height: f32,
    /// Where each label is along its axis.
    places: Vec<f32>,
}

impl<'a> Plot<'a> {
    fn new(surface: &'a Surface) -> Option<Self> {
        let mut series = series(surface);
        let labels = labels(&series.iter().map(|s| s.values.clone()).collect::<Vec<_>>());
        if labels.is_empty() {
            return None;
        }
        for series in &mut series {
            let known: HashMap<&str, f64> = series.values.iter().copied().collect();
            series.row = labels.iter().map(|label| known.get(label).copied()).collect();
        }
        let of_kind = |kind: &'static str| surface.things.iter().filter(move |t| t.kind == kind).collect::<Vec<_>>();
        let option = |name: &str| surface.options.get(name).and_then(|v| v.as_str()).unwrap_or_default();
        let bars = series.iter().filter(|s| s.is_bar()).count();
        let lines = series.len() - bars;
        let stacked = option("stack") == "yes" && bars > 1;
        let side_by_side = if stacked { 1 } else { bars };

        let count = labels.len() as f32;
        let mut length = WIDE;
        if lines == 0 {
            length = (count * (110.0 + 60.0 * side_by_side as f32)).clamp(380.0, WIDE);
        }
        let widest_word = labels.iter().flat_map(|l| l.split_whitespace()).map(|w| text::width(w, AXIS));
        let fits = widest_word.fold(0.0, f32::max) <= length / count - 12.0
            && labels.iter().all(|l| text::wrap(l, AXIS, length / count - 12.0).len() <= 2);
        // Lying down, every label needs a line of its own. With too many of them, a few labels have to do.
        let lying = lines == 0 && !fits && labels.len() <= FEW;

        let mut plot = Self {
            goals: of_kind("goal"),
            notes: of_kind("note"),
            unit: option("unit"),
            series,
            labels,
            stacked,
            lying,
            written: false,
            low: 0.0,
            high: 0.0,
            step: 1.0,
            values: Digits::default(),
            ticks: Digits::default(),
            length,
            height: HIGH,
            places: vec![],
        };
        let goals = plot.goals.iter().filter_map(|g| g.props.get("value")?.as_f64());
        plot.values = Digits::for_all(plot.series.iter().flat_map(|s| s.values.iter().map(|(_, v)| *v)).chain(goals));
        if lying {
            // Room for all bars of a label, but no taller than a screen if that leaves them readable.
            let least = 26.0 * side_by_side as f32 + 14.0;
            plot.length = count * (HIGH * 1.25 / count).clamp(least, least.max(76.0));
            plot.height = LONG;
        }
        plot.places = plot.along_all();
        let room = plot.bar_width() + if side_by_side > 1 { 4.0 } else { 24.0 };
        let widest = plot.series.iter().flat_map(|s| &s.values).map(|(_, v)| text::width(&plot.write(*v), VALUE));
        let widest = widest.fold(0.0, f32::max);
        plot.written = match (bars, lines) {
            // The parts of a stack have to hold their values, which is checked below.
            (_, 0) if stacked => plot.few(),
            (_, 0) => lying || (plot.few() && widest <= room),
            (0, 1) => plot.places.windows(2).all(|w| w[1] - w[0] >= widest + 16.0),
            _ => false,
        };
        plot.set_scale();
        if plot.stacked && plot.written && !plot.fits_inside() {
            plot.written = false;
            plot.set_scale();
        }
        Some(plot)
    }

    fn set_scale(&mut self) {
        let mut seen: Vec<f64> = self.goals.iter().filter_map(|g| g.props.get("value")?.as_f64()).collect();
        for series in self.series.iter().filter(|s| !self.stacked || !s.is_bar()) {
            seen.extend(series.values.iter().map(|(_, v)| *v));
        }
        if self.stacked {
            for i in 0..self.labels.len() {
                let all = || self.series.iter().filter(|s| s.is_bar()).filter_map(|s| s.row[i]);
                seen.extend([all().filter(|v| *v > 0.0).sum::<f64>(), all().filter(|v| *v < 0.0).sum::<f64>()]);
            }
        }
        let (mut low, mut high) = seen.iter().fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
        // The length of a bar and the size of an area mean something only from zero. A line may start higher, if zero is
        // so far away that it would look flat.
        let from_zero = self.series.iter().any(|s| s.is_bar() || s.thing.text("as") == "area");
        if from_zero || low < 0.0 || high - low > high * 0.5 {
            (low, high) = (low.min(0.0), high.max(0.0));
        }
        if low == high {
            (low, high) = (low - 1.0, high + 1.0);
        }
        // Numbers this close to each other have no digits left to tell them apart.
        let least = low.abs().max(high.abs()).max(1e-30) * 1e-13;
        if high - low < least {
            (low, high) = (low - least, high + least);
        }
        self.step = nice((high - low) / 4.0);
        if self.written {
            // A line that starts above zero gets some air below it, and a value left of a lying bar its place.
            let air = if low > 0.0 || (self.lying && low < 0.0) { (high - low) * 0.12 } else { 0.0 };
            (self.low, self.high) = (low - air, high);
        } else {
            (self.low, self.high) = ((low / self.step).floor() * self.step, (high / self.step).ceil() * self.step);
            self.ticks = Digits::apart(&self.grid().collect::<Vec<_>>());
        }
    }

    /// The values of the grid lines.
    fn grid(&self) -> impl Iterator<Item = f64> + use<> {
        let step = self.step;
        ((self.low / step).round() as i64..=(self.high / step).round() as i64).map(move |i| i as f64 * step)
    }

    /// A value the way people write it.
    fn write(&self, value: f64) -> String {
        self.values.write(value, self.unit)
    }

    /// Whether there are few enough bars, or parts of bars, to write on each.
    fn few(&self) -> bool {
        self.labels.len() * self.series.iter().filter(|s| s.is_bar()).count() <= FEW
    }

    /// Whether every part of the stacked bars has room for its value. Nothing on top of something needs none, but where
    /// there is nothing at all, only the scale can say so.
    fn fits_inside(&self) -> bool {
        (0..self.labels.len()).all(|i| {
            let mut parts = self.series.iter().filter(|s| s.is_bar()).filter_map(|s| s.row[i]).peekable();
            let empty = parts.peek().is_none();
            let (nothing, parts): (Vec<_>, Vec<_>) = parts.partition(|v| *v == 0.0);
            parts.iter().all(|v| self.has_room(*v, &self.write(*v)))
                && (empty || nothing.is_empty() || !parts.is_empty())
        })
    }

    fn has_room(&self, value: f64, written: &str) -> bool {
        let long = (self.reach(value) - self.reach(0.0)).abs() - 3.0;
        let (wide, high) = if self.lying { (long, self.bar_width()) } else { (self.bar_width(), long) };
        high > VALUE.size * LEADING && wide > text::width(written, VALUE) + 8.0
    }

    /// Where the value of a bar is written, as the distance of its middle from the tip, and in which color. That is
    /// outside the bar, unless the line of a goal would run through it there.
    fn beside_the_tip(&self, value: f64, written: &str, size: f32, gap: f32) -> (f32, &'static str) {
        let away = if value < 0.0 { -1.0 } else { 1.0 };
        let goals = self.goals.iter().filter_map(|g| g.props.get("value")?.as_f64());
        let mut goals: Vec<f32> = goals.map(|g| (self.reach(g) - self.reach(value)) * away).collect();
        goals.sort_by(f32::total_cmp);
        let clear = |middle: f32| goals.iter().all(|g| (g - middle).abs() > size / 2.0 + 1.0);
        let (outside, inside) = (gap + size / 2.0, -gap - size / 2.0);
        if !clear(outside) && self.has_room(value, written) && clear(inside) {
            return (inside, "on-color");
        }
        // Without room in the bar, it goes past the lines that are in the way.
        let past =
            goals.iter().fold(outside, |at, g| if (g - at).abs() > size / 2.0 + 1.0 { at } else { g + inside.abs() });
        (past, "ink")
    }

    /// How far beyond the tip of a bar what is written there goes, if anything is.
    fn written_beyond(&self, value: f64) -> f32 {
        let written = self.write(value);
        let (size, gap) = if self.lying { (text::width(&written, VALUE), 10.0) } else { (VALUE.size * LEADING, 4.0) };
        let (middle, _) = self.beside_the_tip(value, &written, size, gap);
        (middle + size / 2.0).max(0.0)
    }

    /// The distance of a value from the low end of the scale.
    fn reach(&self, value: f64) -> f32 {
        ((value - self.low) / (self.high - self.low)) as f32 * self.height
    }

    fn slot(&self) -> f32 {
        self.length / self.labels.len() as f32
    }

    fn bar_width(&self) -> f32 {
        let bars = if self.stacked { 1 } else { self.series.iter().filter(|s| s.is_bar()).count().max(1) };
        self.slot() * 0.7 / bars as f32
    }

    fn along(&self, i: usize) -> f32 {
        self.places[i]
    }

    /// Where the labels are along their axis. Lines run from edge to edge, and labels that are numbers keep their
    /// distances.
    fn along_all(&self) -> Vec<f32> {
        let count = self.labels.len();
        if count == 1 || self.series.iter().any(Series::is_bar) {
            return (0..count).map(|i| (i as f32 + 0.5) * self.slot()).collect();
        }
        let numbers = numbers(self.labels.iter().copied()).filter(|n| (n[count - 1] - n[0]).is_finite());
        let part = |i: usize| match &numbers {
            Some(n) => (n[i] - n[0]) / (n[count - 1] - n[0]),
            None => i as f64 / (count - 1) as f64,
        };
        (0..count).map(|i| part(i) as f32 * self.length).collect()
    }

    /// A point of the plot. The origin is the upper left corner.
    fn at(&self, along: f32, reach: f32) -> [f32; 2] {
        if self.lying { [reach, along] } else { [along, self.height - reach] }
    }

    /// Back to front.
    fn paint(&self) -> Vec<Node> {
        let mut nodes = vec![self.scale()];
        nodes.extend(self.label_nodes());
        nodes.extend(self.areas());
        nodes.extend(self.bars());
        nodes.extend(self.lines());
        nodes.extend(self.points());
        nodes.extend(self.names_at_the_side());
        let (notes, top) = self.note_nodes();
        nodes.extend(notes);
        nodes.extend(self.legend(top));
        nodes
    }

    /// The baseline, and grid lines with their values unless every value is written out.
    fn scale(&self) -> Node {
        let mut shapes = Vec::new();
        let mut line = |value: f64, strength: &str| {
            let reach = self.reach(value);
            shapes.push(straight(self.at(0.0, reach), self.at(self.length, reach), strength, false));
        };
        let base = self.low.max(0.0).min(self.high);
        let mut left = 0.0;
        if !self.written {
            self.grid().for_each(|value| line(value, "ink/10"));
            line(base, "ink/35");
            for value in self.grid() {
                let written = self.ticks.write(value, self.unit);
                let [x, y] = self.at(0.0, self.reach(value));
                let at = [x - 16.0 - text::width(&written, AXIS), y - AXIS.size * LEADING / 2.0];
                left = at[0].min(left);
                shapes.push(Shape::text(at, vec![written], AXIS, LEADING, "ink/60"));
            }
        } else if self.low <= 0.0 {
            line(base, "ink/35");
        }
        let size = if self.lying { [self.height, self.length] } else { [self.length, self.height] };
        let area = Rect::new(left, 0.0, size[0] + 1.0 - left, size[1]);
        plain(" scale".into(), [0.0, 0.0], area, Enter::Fade, shapes)
    }

    fn label_nodes(&self) -> Vec<Node> {
        let high = AXIS.size * LEADING;
        if self.lying {
            let rows = self.labels.iter().enumerate().map(|(i, label)| {
                let mut lines = text::wrap(label, AXIS, 300.0);
                if lines.len() > 2 {
                    let rest = lines.split_off(1).join(" ");
                    lines.push(text::clip(&rest, AXIS, 300.0));
                }
                let width = lines.iter().map(|l| text::width(l, AXIS)).fold(0.0, f32::max);
                let area = Rect::new(-width, -high * lines.len() as f32 / 2.0, width, high * lines.len() as f32);
                let text = lines.iter().enumerate().map(|(row, line)| {
                    let at = [-text::width(line, AXIS), area.y + row as f32 * high];
                    Shape::text(at, vec![line.clone()], AXIS, LEADING, "ink/85")
                });
                plain(format!(" label {label}"), [-18.0, self.along(i)], area, Enter::Fade, text.collect())
            });
            return rows.collect();
        }
        // Labels that do not fit side by side are thinned out evenly.
        let slot = self.slot().max(self.along(1.min(self.labels.len() - 1)) - self.along(0));
        let bars = self.series.iter().any(Series::is_bar);
        let lines_of = |label: &str| {
            if bars { text::wrap(label, AXIS, (slot - 12.0).max(60.0)) } else { vec![label.to_owned()] }
        };
        let width_of = |lines: &[String]| lines.iter().map(|l| text::width(l, AXIS)).fold(0.0, f32::max);
        // What is written under a bar that goes down has its place first.
        let down = self.written && self.series.iter().any(|s| s.is_bar() && s.values.iter().any(|(_, v)| *v < 0.0));
        let top = self.height + 14.0 + if down && !self.stacked { VALUE.size * LEADING } else { 0.0 };
        // And so has what is written under a dip.
        let dips = self.series.iter().filter(|s| !s.is_bar()).flat_map(|series| {
            let (course, labels) = (self.course(series), self.known(series).map(|(label, _)| label));
            let written = labels.enumerate().filter(|(i, l)| self.is_written(series, l) && dips(&course, *i));
            written.map(|(i, _)| course[i][1] + BELOW + VALUE.size * LEADING + 4.0).collect::<Vec<_>>()
        });
        let top = dips.fold(top, f32::max);
        let mut free_from = f32::MIN;
        let mut nodes = Vec::new();
        for (i, label) in self.labels.iter().enumerate() {
            let (x, lines) = (self.along(i), lines_of(label));
            let width = width_of(&lines);
            if x - width / 2.0 < free_from {
                continue;
            }
            free_from = x + width / 2.0 + 14.0;
            let area = Rect::new(-width / 2.0, 0.0, width, high * lines.len() as f32);
            let text = Shape::text([0.0, 0.0], lines, AXIS, LEADING, "ink/75").centered();
            nodes.push(plain(format!(" label {label}"), [x, top], area, Enter::Fade, vec![text]));
        }
        nodes
    }

    fn bars(&self) -> Vec<Node> {
        let bars: Vec<&Series> = self.series.iter().filter(|s| s.is_bar()).collect();
        let width = self.bar_width();
        let high = VALUE.size * LEADING;
        let mut nodes = Vec::new();
        for (i, label) in self.labels.iter().enumerate() {
            let (mut above, mut below) = (0.0, 0.0);
            for (place, series) in bars.iter().enumerate() {
                let Some(value) = series.row[i] else { continue };
                let pile = if value < 0.0 { &mut below } else { &mut above };
                let from = if self.stacked { *pile } else { 0.0 };
                *pile += value;
                let offset = if self.stacked { 0.0 } else { (place as f32 - (bars.len() - 1) as f32 / 2.0) * width };
                let thick = if bars.len() > 1 && !self.stacked { width - (width * 0.25).min(5.0) } else { width };
                let base = self.at(self.along(i) + offset, self.reach(from));
                let tip = self.at(self.along(i) + offset, self.reach(from + value));
                // Even nothing gets a sliver, so that it can be seen and pointed at.
                let long = if self.lying { tip[0] - base[0] } else { tip[1] - base[1] };
                let forward = if (value < 0.0) == self.lying { -1.0 } else { 1.0 };
                let gap = if self.stacked && from != 0.0 { (long.abs() * 0.5).min(3.0) } else { 0.0 };
                let (start, long) = (gap * forward, (long.abs() - gap).max(2.0));
                let first = if forward < 0.0 { start - long } else { start };
                let rect = if self.lying {
                    Rect::new(first, -thick / 2.0, long, thick)
                } else {
                    Rect::new(-thick / 2.0, first, thick, long)
                };
                let mut shapes = vec![Shape::Rect {
                    rect,
                    r: 7.0,
                    fill: Some(series.paint(label)),
                    stroke: None,
                    width: 0.0,
                    lift: false,
                }];
                let written = self.write(value);
                let wide = text::width(&written, VALUE);
                if self.stacked {
                    if self.few() && self.has_room(value, &written) {
                        let at = [rect.center()[0], rect.center()[1] - high / 2.0];
                        shapes.push(Shape::text(at, vec![written], VALUE, LEADING, "on-color").centered());
                    }
                } else if self.written {
                    let (size, gap) = if self.lying { (wide, 10.0) } else { (high, 4.0) };
                    let (out, ink) = self.beside_the_tip(value, &written, size, gap);
                    let middle = if forward < 0.0 { first - out } else { first + long + out };
                    let at = if self.lying { [middle, -high / 2.0] } else { [0.0, middle - high / 2.0] };
                    shapes.push(Shape::text(at, vec![written], VALUE, LEADING, ink).centered());
                }
                let enter = if self.lying { Enter::Reach } else { Enter::Rise };
                nodes.push(part(series.thing, label, base, rect, enter, shapes));
            }
        }
        nodes
    }

    /// The points of a line or area, as far as it has them.
    fn course(&self, series: &Series) -> Vec<[f32; 2]> {
        let known = series.row.iter().enumerate().filter_map(|(i, v)| Some((i, (*v)?)));
        known.map(|(i, v)| self.at(self.along(i), self.reach(v))).collect()
    }

    /// The labels that a series has values for, with those values.
    fn known(&self, series: &Series) -> impl Iterator<Item = (&'a str, f64)> {
        self.labels.iter().zip(&series.row).filter_map(|(label, value)| Some((*label, (*value)?)))
    }

    /// Whether the value of a line is written at this label.
    fn is_written(&self, series: &Series, label: &str) -> bool {
        self.written || series.stands_out(label)
    }

    /// What is under the lines of areas, behind the bars.
    fn areas(&self) -> Vec<Node> {
        let base = self.at(0.0, self.reach(self.low.max(0.0)))[1];
        self.curves(
            "area",
            |s| s.thing.text("as") == "area",
            |points, color| Shape::Area { points, base, fill: color.to_owned() },
        )
    }

    /// The lines themselves, in front of the bars.
    fn lines(&self) -> Vec<Node> {
        self.curves(
            "line",
            |s| !s.is_bar(),
            |points, color| Shape::Curve { points, stroke: ink(color), width: 3.5, dashed: false, heads: [false; 2] },
        )
    }

    fn curves(
        &self,
        what: &str,
        which: impl Fn(&Series) -> bool,
        shape: impl Fn(Vec<[f32; 2]>, &str) -> Shape,
    ) -> Vec<Node> {
        let area = Rect::new(0.0, 0.0, self.length, self.height);
        let curves = self.series.iter().filter(|s| which(s)).filter_map(|series| {
            let shapes = vec![shape(smooth(&self.course(series))?, &series.color)];
            // The space in front keeps the key apart from those of things and of their values.
            Some(plain(format!(" {what} {}", series.thing.id), [0.0, 0.0], area, Enter::Draw, shapes))
        });
        curves.collect()
    }

    /// What a person can point at on a line, with the values that are written out.
    fn points(&self) -> Vec<Node> {
        let high = VALUE.size * LEADING;
        let mut nodes = Vec::new();
        for series in self.series.iter().filter(|s| !s.is_bar()) {
            let course = self.course(series);
            for (i, ((label, value), at)) in self.known(series).zip(&course).enumerate() {
                let chosen = series.stands_out(label);
                let mut shapes = Vec::new();
                if course.len() <= FEW || chosen {
                    let size = if chosen { 17.0 } else { 11.0 };
                    shapes.push(Shape::Rect {
                        rect: Rect::centered([0.0, 0.0], [size; 2]),
                        r: size / 2.0,
                        fill: Some(ink(&series.color)),
                        stroke: Some("canvas".into()),
                        width: 3.0,
                        lift: false,
                    });
                }
                if self.is_written(series, label) {
                    // Below a dip and above everything else, where the line does not run.
                    let top = if dips(&course, i) { BELOW } else { -high - 12.0 };
                    let written = self.write(value);
                    let text = Shape::text([0.0, top], vec![written], VALUE, LEADING, "ink").centered();
                    shapes.push(text.with_halo("canvas"));
                }
                let area = Rect::centered([0.0, 0.0], [30.0, 30.0]);
                nodes.push(part(series.thing, label, *at, area, Enter::Pop, shapes));
            }
        }
        nodes
    }

    /// The names of lines and goals, beside their ends and clear of each other.
    fn names_at_the_side(&self) -> Vec<Node> {
        let high = NAME.size * LEADING;
        let mut names: Vec<(&Thing, f32, String, Option<Shape>, String)> = Vec::new();
        for series in self.series.iter().filter(|s| !s.is_bar()) {
            // One without any values stands at the bottom, so that it can still be seen and named.
            let end = self.course(series).last().map_or_else(|| self.at(0.0, self.reach(self.low))[1], |last| last[1]);
            names.push((series.thing, end, series.thing.text("title").to_owned(), None, ink(&series.color)));
        }
        let mut nodes = Vec::new();
        for goal in &self.goals {
            let color = ink(if goal.text("color").is_empty() { "ink" } else { goal.text("color") });
            let value = goal.props.get("value").and_then(|v| v.as_f64()).unwrap_or_default();
            let written = format!("{} {}", goal.text("title"), self.write(value)).trim().to_owned();
            let reach = self.reach(value);
            if self.lying {
                let wide = text::width(&written, NAME);
                let area = Rect::new(-wide / 2.0, 6.0, wide, high);
                let line = straight([0.0, -self.length], [0.0, 0.0], &color, true);
                let text = Shape::text([0.0, 6.0], vec![written], NAME, LEADING, color).centered();
                nodes.push(whole(goal, [reach, self.length], area, Enter::Draw, vec![line, text]));
            } else {
                let line = straight([-self.length, 0.0], [0.0, 0.0], &color, true);
                names.push((goal, self.at(0.0, reach)[1], written, Some(line), color));
            }
        }
        names.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut tops: Vec<f32> = names.iter().map(|(_, y, ..)| y - high / 2.0).collect();
        apart(&mut tops, high + 2.0);
        for ((thing, y, name, line, color), top) in names.into_iter().zip(tops) {
            let area = Rect::new(18.0, top - y, text::width(&name, NAME).max(20.0), high);
            let enter = if line.is_some() { Enter::Draw } else { Enter::Fade };
            let text = Shape::text([area.x, area.y], vec![name], NAME, LEADING, color);
            nodes.push(whole(thing, [self.length, y], area, enter, line.into_iter().chain([text]).collect()));
        }
        nodes
    }

    /// Notes, and the height above the plot from which on there is room for the legend.
    fn note_nodes(&self) -> (Vec<Node>, f32) {
        let high = NOTE.size * LEADING;
        let head = if self.written && !self.lying { -VALUE.size * LEADING - 12.0 } else { -10.0 };
        let mut placed: Vec<Rect> = Vec::new();
        let mut nodes = Vec::new();
        for note in &self.notes {
            let Some(i) = self.labels.iter().position(|l| *l == note.text("on")) else { continue };
            let color = ink(if note.text("color").is_empty() { "ink" } else { note.text("color") });
            let values = |piled: bool| {
                self.series.iter().filter(move |s| (self.stacked && s.is_bar()) == piled).filter_map(|s| s.row[i])
            };
            let pile: f64 = values(true).filter(|v| *v > 0.0).sum();
            let most = values(false).fold(pile.max(self.low.max(0.0)), f64::max);
            let end = self.at(self.along(i), self.reach(most));
            if self.lying {
                let text = text::clip(note.text("text"), NOTE, 420.0);
                let wide = text::width(&text, NOTE);
                let first = end[0] + if self.stacked { 10.0 } else { self.written_beyond(most) + 16.0 };
                // Another note about the same label stands behind the earlier ones.
                let row = placed.iter().filter(|r| r.y == end[1]);
                let from = row.map(|r| r.right() + 36.0).fold(first, f32::max);
                // The line of a goal just there would run through how it begins.
                let goals = self.goals.iter().filter_map(|g| g.props.get("value")?.as_f64()).map(|g| self.reach(g));
                let mut goals: Vec<f32> = goals.collect();
                goals.sort_by(f32::total_cmp);
                let clear = |at: f32, goal: &f32| if (at - 6.0..at + 60.0).contains(goal) { goal + 10.0 } else { at };
                let at = [goals.iter().fold(from, clear), end[1]];
                placed.push(Rect::new(at[0], at[1], wide, high));
                let text = Shape::text([0.0, -high / 2.0], vec![text], NOTE, LEADING, color);
                nodes.push(whole(note, at, Rect::new(0.0, -high / 2.0, wide, high), Enter::Fade, vec![text]));
                continue;
            }
            let lines = text::wrap(note.text("text"), NOTE, 230.0);
            let wide = lines.iter().map(|l| text::width(l, NOTE)).fold(0.0, f32::max);
            let tall = high * lines.len() as f32;
            let center = end[0].clamp(wide / 2.0, (self.length - wide / 2.0).max(wide / 2.0));
            let mut rect = Rect::new(center - wide / 2.0, head - 22.0 - tall, wide, tall);
            while let Some(hit) = placed.iter().find(|r| r.grow(10.0).overlaps(&rect)) {
                rect.y = hit.y - 12.0 - tall;
            }
            placed.push(rect);
            // From the note down to the value, stopping short of what is written there.
            let bar = !self.stacked && self.series.iter().any(|s| s.is_bar() && s.row[i] == Some(most));
            let foot = match self.written {
                true if bar => end[1] - self.written_beyond(most) - 4.0,
                true => end[1] - VALUE.size * LEADING - 8.0,
                false => end[1] - 10.0,
            };
            let at = [end[0], rect.bottom()];
            let area = Rect::new(rect.x - at[0], -tall, wide, tall);
            let line = straight([0.0, 5.0], [0.0, (foot - at[1]).max(8.0)], "ink/40", false);
            let text = Shape::text([area.center()[0], -tall], lines, NOTE, LEADING, color).centered();
            nodes.push(whole(note, at, area, Enter::Fade, vec![line, text]));
        }
        (nodes, placed.iter().map(|r| r.y).fold(head, f32::min))
    }

    /// What the colours of the bars mean, above everything else.
    fn legend(&self, top: f32) -> Vec<Node> {
        let high = NAME.size * LEADING;
        let mut nodes = Vec::new();
        let (mut x, mut row) = (0.0, 0.0);
        for series in self.series.iter().filter(|s| s.is_bar()) {
            let name = text::clip(series.thing.text("title"), NAME, 360.0);
            let wide = 26.0 + text::width(&name, NAME);
            if x > 0.0 && x + wide > self.length.max(self.height) {
                (x, row) = (0.0, row + high + 8.0);
            }
            let chip = Shape::Rect {
                rect: Rect::new(0.0, high / 2.0 - 8.0, 16.0, 16.0),
                r: 5.0,
                fill: Some(series.color.clone()),
                stroke: None,
                width: 0.0,
                lift: false,
            };
            let text = Shape::text([26.0, 0.0], vec![name], NAME, LEADING, "ink");
            let area = Rect::new(0.0, 0.0, wide, high);
            nodes.push(whole(series.thing, [x, row], area, Enter::Fade, vec![chip, text]));
            x += wide + 34.0;
        }
        // Rows were counted downwards, and the last one ends above the notes.
        nodes.iter_mut().for_each(|n| n.at[1] += top - 26.0 - high - row);
        nodes
    }
}

/// A chart without any value still shows what is in it, so that it can be talked about.
fn nothing_yet(surface: &Surface) -> Vec<Node> {
    let high = NAME.size * LEADING;
    let rows = surface.things.iter().enumerate().map(|(i, thing)| {
        let name = Some(thing.text("title")).filter(|t| !t.is_empty()).unwrap_or(&thing.id);
        let text = if thing.kind == "series" { format!("{name}: no values yet") } else { name.to_owned() };
        let text = text::clip(&text, NAME, 600.0);
        let area = Rect::new(0.0, 0.0, text::width(&text, NAME), high);
        let shape = Shape::text([0.0, 0.0], vec![text], NAME, LEADING, "ink/60");
        whole(thing, [0.0, i as f32 * (high + 12.0)], area, Enter::Fade, vec![shape])
    });
    rows.collect()
}

/// Whether a line comes down to this point from both sides.
fn dips(course: &[[f32; 2]], i: usize) -> bool {
    let mut beside = [i.checked_sub(1), Some(i + 1)].into_iter().flatten().filter_map(|n| course.get(n));
    course.len() > 1 && beside.all(|n| n[1] < course[i][1] - 1.0)
}

/// Where a text is, or nothing for any other shape.
fn text_area(shape: &Shape) -> Option<Rect> {
    let Shape::Text { at: [x, y], lines, size, leading, weight, align, .. } = shape else { return None };
    let wide = lines.iter().map(|l| text::width(l, Style::body(*size, *weight))).fold(0.0, f32::max);
    let left = if *align == Align::Center { x - wide / 2.0 } else { *x };
    Some(Rect::new(left, *y, wide, size * leading * lines.len() as f32))
}

/// Donuts side by side, each with a list of its slices.
fn donuts(surface: &Surface) -> Vec<Node> {
    let unit = surface.options.get("unit").and_then(|v| v.as_str()).unwrap_or_default();
    let notes: Vec<&Thing> = surface.things.iter().filter(|t| t.kind == "note").collect();
    let mut nodes: Vec<Node> = Vec::new();
    let mut left = 0.0;
    for Series { thing, values, .. } in series(surface) {
        let center = [left + RADIUS[1], 0.0];
        let total: f64 = values.iter().map(|(_, v)| v).sum();
        let row = (RADIUS[1] * 2.0 / values.len().max(1) as f32).clamp(30.0, 50.0);
        let name_width = values.iter().map(|(l, _)| text::width(&text::clip(l, NAME, 300.0), NAME)).fold(0.0, f32::max);
        let digits = Digits::for_all(values.iter().map(|(_, v)| *v));
        let written: Vec<String> = values.iter().map(|(_, v)| digits.write(*v, unit)).collect();
        let value_width = written.iter().map(|w| text::width(w, VALUE)).fold(0.0, f32::max);
        let mut from = -FRAC_PI_2;
        let mut right = RADIUS[1];
        for (i, (label, value)) in values.iter().enumerate() {
            let share = if total > 0.0 { (value / total) as f32 } else { 0.0 };
            let color = match thing.text("color") {
                "" => TURNS[i % TURNS.len()].to_owned(),
                // One colour, getting lighter from slice to slice.
                color => format!("{color}/{}", 100 - 70 * i / values.len()),
            };
            let color = if thing.list("highlight").next().is_some() {
                faded(thing, label, color.split('/').next().unwrap_or_default())
            } else {
                color
            };
            let (high, y) = (NAME.size * LEADING, (i as f32 - (values.len() - 1) as f32 / 2.0) * row);
            let x = RADIUS[1] + 60.0;
            let percent = format!("{:.0}%", share * 100.0);
            // Values that are percentages already need no second one.
            let columns: &[(f32, &str, &str)] = &[
                (x + 28.0, &text::clip(label, NAME, 300.0), "ink"),
                (x + 28.0 + name_width + 30.0, &written[i], "ink"),
                (x + 28.0 + name_width + 30.0 + value_width + 20.0, if unit == "%" { "" } else { &percent }, "ink/60"),
            ];
            let mut shapes = vec![
                Shape::Arc { inner: RADIUS[0], outer: RADIUS[1], from, sweep: share * TAU, fill: color.clone() },
                Shape::Rect {
                    rect: Rect::new(x, y - 8.0, 16.0, 16.0),
                    r: 5.0,
                    fill: Some(color),
                    stroke: None,
                    width: 0.0,
                    lift: false,
                },
            ];
            let texts = columns.iter().filter(|(_, text, _)| !text.is_empty());
            shapes.extend(texts.map(|(x, text, fill)| {
                Shape::text([*x, y - high / 2.0], vec![(*text).to_owned()], NAME, LEADING, *fill)
            }));
            let end = columns.iter().map(|(x, text, _)| x + text::width(text, NAME)).fold(0.0, f32::max);
            let area = Rect::new(x, y - high / 2.0, end - x, high);
            nodes.push(part(thing, label, center, area, Enter::Draw, shapes));
            right = right.max(end);
            let mut beside = end + 36.0;
            for note in notes.iter().filter(|n| n.text("on") == *label) {
                let lines = text::clip(note.text("text"), NOTE, 320.0);
                let color = ink(if note.text("color").is_empty() { "ink" } else { note.text("color") });
                let area = Rect::new(0.0, -high / 2.0, text::width(&lines, NOTE), high);
                let text = Shape::text([0.0, -high / 2.0], vec![lines], NOTE, LEADING, color);
                let at = [center[0] + beside, y];
                right = right.max(beside + area.w);
                beside += area.w + 36.0;
                let mut node = whole(note, at, area, Enter::Fade, vec![text]);
                // Two donuts can have the label, and then the note stands beside both.
                if nodes.iter().any(|n| n.key == node.key) {
                    node.key = format!("{} {}", note.id, thing.id);
                }
                nodes.push(node);
            }
            from += share * TAU;
        }
        let title = text::wrap(thing.text("title"), AXIS, RADIUS[0] * 1.5);
        let (big, small) = (TOTAL.size * LEADING, AXIS.size * LEADING * title.len() as f32);
        let sum = if unit == "%" { String::new() } else { digits.write(total, unit) };
        let top = -(small + if sum.is_empty() { 0.0 } else { big }) / 2.0;
        let mut shapes = vec![Shape::text([0.0, -top - small], title, AXIS, LEADING, "ink/75").centered()];
        if !sum.is_empty() {
            shapes.push(Shape::text([0.0, top], vec![sum], TOTAL, LEADING, "ink").centered());
        }
        let area = Rect::centered([0.0, 0.0], [RADIUS[1] * 2.0; 2]);
        // The middle goes underneath, so that pointing at a slice finds the slice.
        let first = nodes.iter().position(|n| n.thing.as_deref() == Some(&thing.id)).unwrap_or(nodes.len());
        nodes.insert(first, whole(thing, center, area, Enter::Fade, shapes));
        left = center[0] + right + 90.0;
    }
    nodes
}

/// The step between grid lines: 1, 2, 2.5 or 5 times a power of ten.
fn nice(rough: f64) -> f64 {
    let power = 10f64.powf(rough.log10().floor());
    [1.0, 2.0, 2.5, 5.0, 10.0].map(|m| m * power).into_iter().find(|s| *s >= rough * 0.999).unwrap_or(rough)
}

/// More decimals than this no number has in a computer.
const MOST: usize = 14;

/// How exactly numbers are written that stand in one picture.
#[derive(Clone, Copy, Default, PartialEq)]
struct Digits {
    /// Decimals beyond those that a number of its size usually gets.
    more: usize,
    /// Millions and billions are written out.
    long: bool,
}

impl Digits {
    /// As few as possible, but values that differ also read differently.
    fn for_all(values: impl Iterator<Item = f64>) -> Self {
        let mut values: Vec<f64> = values.collect();
        values.sort_by(f64::total_cmp);
        // What only differs because computers calculate in binary is the same.
        values.dedup_by(|a, b| (*a - *b).abs() <= a.abs().max(b.abs()) * 1e-14);
        Self::apart(&values)
    }

    /// The same for values that all differ and are sorted.
    fn apart(values: &[f64]) -> Self {
        let short = (0..=3).map(|more| Self { more, long: false });
        let long = (0..=MOST).map(|more| Self { more, long: true });
        let apart = |digits: &Self| {
            let written: Vec<String> = values.iter().map(|v| digits.write(*v, "")).collect();
            written.windows(2).all(|w| w[0] != w[1])
        };
        short.chain(long).find(apart).unwrap_or(Self { more: MOST, long: true })
    }

    fn write(self, value: f64, unit: &str) -> String {
        let size = value.abs();
        let sign = if value < 0.0 { "−" } else { "" };
        let text = if size > 0.0 && size < 1e-4 {
            let digits = 2 + self.more;
            let text = format!("{size:.digits$e}");
            let (number, power) = text.split_once('e').unwrap_or((&text, "0"));
            format!("{}e{power}", grouped(number))
        } else {
            let (scaled, suffix) = match size {
                s if s >= 1e12 && !self.long => (size / 1e12, "T"),
                s if s >= 1e9 && !self.long => (size / 1e9, "B"),
                s if s >= 1e6 && !self.long => (size / 1e6, "M"),
                _ => (size, ""),
            };
            let usual = match scaled {
                s if s >= 1000.0 => 0,
                s if s >= 100.0 => 1,
                s if s >= 1.0 || s == 0.0 => 2,
                // Three digits that are not zero.
                s => 2 + (-s.log10().floor()) as usize,
            };
            let decimals = usual + self.more;
            grouped(&format!("{scaled:.decimals$}")) + suffix
        };
        with_unit(sign, &text, unit)
    }
}

/// Thousands apart, and no zeros at the end.
fn grouped(digits: &str) -> String {
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let mut text = String::new();
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            text.push(',');
        }
        text.push(digit);
    }
    let fraction = fraction.trim_end_matches('0');
    if fraction.is_empty() { text } else { format!("{text}.{fraction}") }
}

fn with_unit(sign: &str, text: &str, unit: &str) -> String {
    match unit.trim() {
        "" => format!("{sign}{text}"),
        "%" | "°" | "°C" | "°F" => format!("{sign}{text}{}", unit.trim()),
        "€" | "$" | "£" | "¥" => format!("{sign}{}{text}", unit.trim()),
        unit => format!("{sign}{text} {unit}"),
    }
}

/// Cubic curves through all points that never swing past a value, or nothing for fewer than two points.
fn smooth(points: &[[f32; 2]]) -> Option<Vec<[f32; 2]>> {
    if points.len() < 2 {
        return None;
    }
    let slope = |a: [f32; 2], b: [f32; 2]| (b[1] - a[1]) / (b[0] - a[0]).max(f32::EPSILON);
    let slopes: Vec<f32> = points.windows(2).map(|w| slope(w[0], w[1])).collect();
    let tangent = |i: usize| match (i.checked_sub(1).map(|p| slopes[p]), slopes.get(i)) {
        (Some(before), Some(after)) if before * after > 0.0 => 2.0 * before * after / (before + after),
        (Some(_), Some(_)) => 0.0,
        (before, after) => before.or(after.copied()).unwrap_or_default(),
    };
    let mut curve = vec![points[0]];
    for (i, pair) in points.windows(2).enumerate() {
        let ([ax, ay], [bx, by]) = (pair[0], pair[1]);
        let third = (bx - ax) / 3.0;
        curve.extend([[ax + third, ay + tangent(i) * third], [bx - third, by - tangent(i + 1) * third], [bx, by]]);
    }
    Some(curve)
}

/// Moves sorted positions so that neighbours are at least `least` apart, sharing the way between those above and below.
fn apart(positions: &mut [f32], least: f32) {
    for _ in 0..positions.len() * 4 {
        for i in 1..positions.len() {
            let short = least - (positions[i] - positions[i - 1]);
            if short > 0.01 {
                positions[i - 1] -= short / 2.0;
                positions[i] += short / 2.0;
            }
        }
    }
}

fn straight(a: [f32; 2], b: [f32; 2], stroke: &str, dashed: bool) -> Shape {
    let on = |t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    let points = vec![a, on(1.0 / 3.0), on(2.0 / 3.0), b];
    Shape::Curve {
        points,
        stroke: stroke.to_owned(),
        width: if dashed { 2.0 } else { 1.25 },
        dashed,
        heads: [false; 2],
    }
}

fn moved(rect: Rect, by: [f32; 2]) -> Rect {
    Rect::new(rect.x + by[0], rect.y + by[1], rect.w, rect.h)
}

/// Something nobody can point at.
fn plain(key: String, at: [f32; 2], area: Rect, enter: Enter, shapes: Vec<Shape>) -> Node {
    Node { key, thing: None, part: None, n: None, at, area, traced: false, drag: false, enter, shapes }
}

/// The node that stands for a whole thing.
fn whole(thing: &Thing, at: [f32; 2], area: Rect, enter: Enter, shapes: Vec<Shape>) -> Node {
    let (thing, n) = (thing.id.clone(), thing.n);
    Node {
        key: thing.clone(),
        thing: Some(thing),
        part: None,
        n: Some(n),
        at,
        area,
        traced: false,
        drag: false,
        enter,
        shapes,
    }
}

/// The node of one value of a series.
fn part(thing: &Thing, label: &str, at: [f32; 2], area: Rect, enter: Enter, shapes: Vec<Shape>) -> Node {
    let key = format!("{} {label}", thing.id);
    let (thing, part) = (Some(thing.id.clone()), Some(label.to_owned()));
    Node { key, thing, part, n: None, at, area, traced: false, drag: false, enter, shapes }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::stage::{Stage, tests::stage};

    fn chart(options: Value, things: Vec<Value>) -> Stage {
        let mut open = json!({"op": "open", "surface": "s", "module": "chart"});
        open.as_object_mut().unwrap().extend(options.as_object().unwrap().clone());
        stage(Value::Array([vec![open], things].concat()))
    }

    fn paint(stage: &Stage) -> Vec<Node> {
        Chart.paint(stage.current().unwrap()).nodes
    }

    fn node(stage: &Stage, key: &str) -> Node {
        paint(stage).into_iter().find(|n| n.key == key).unwrap_or_else(|| panic!("no node {key}"))
    }

    fn area(stage: &Stage, key: &str) -> Rect {
        let node = node(stage, key);
        moved(node.area, node.at)
    }

    fn sold(values: Value) -> Value {
        json!({"kind": "series", "id": "sold", "title": "Sold", "values": values})
    }

    #[test]
    fn bars_are_as_long_as_their_values_and_stand_on_one_line() {
        let stage = chart(json!({}), vec![sold(json!({"Jan": 50, "Feb": 100, "Mar": -25}))]);
        let [jan, feb, mar] = ["sold Jan", "sold Feb", "sold Mar"].map(|key| area(&stage, key));
        assert!((feb.h - 2.0 * jan.h).abs() < 0.1 && (feb.h - 4.0 * mar.h).abs() < 0.1);
        assert!((jan.bottom() - feb.bottom()).abs() < 0.1 && (mar.y - jan.bottom()).abs() < 0.1);
        assert_eq!(node(&stage, "sold Feb").part.as_deref(), Some("Feb"));
    }

    #[test]
    fn one_value_changes_without_the_others() {
        let before = chart(json!({}), vec![sold(json!({"Jan": 50, "Feb": 100}))]);
        let after = before.apply(&[json!({"op": "set", "id": "sold", "values": {"Jan": 80}})]).unwrap().stage;
        assert_eq!(area(&before, "sold Feb"), area(&after, "sold Feb"));
        assert!(area(&after, "sold Jan").h > area(&before, "sold Jan").h);
    }

    #[test]
    fn stacked_bars_stand_on_each_other() {
        let two = |stack: &str| {
            let more = json!({"kind": "series", "id": "more", "values": {"Jan": 30}});
            chart(json!({"stack": stack}), vec![sold(json!({"Jan": 50})), more])
        };
        let [low, high] = ["sold Jan", "more Jan"].map(|key| area(&two("yes"), key));
        assert_eq!(low.x, high.x);
        assert!(high.bottom() <= low.y && low.y - high.bottom() < 6.0);
        let [one, other] = ["sold Jan", "more Jan"].map(|key| area(&two("no"), key));
        assert!(one.right() < other.x && (one.bottom() - other.bottom()).abs() < 0.1);
    }

    #[test]
    fn a_stack_of_nothing_has_a_scale() {
        let stack = |value: i32, label: &str| {
            let more = json!({"kind": "series", "id": "more", "values": {label: value}});
            chart(json!({"stack": "yes"}), vec![sold(json!({label: value})), more])
        };
        let texts = |stage: &Stage| {
            let nodes = paint(stage);
            let shapes = nodes.iter().filter(|n| n.thing.is_none()).flat_map(|n| &n.shapes);
            shapes.filter(|s| matches!(s, Shape::Text { lines, .. } if lines.iter().any(|l| l == "0"))).count()
        };
        for label in ["Jan", "A label that is far too long to stand below a bar"] {
            assert_eq!(texts(&stack(0, label)), 1, "{label}");
            assert_eq!(texts(&stack(50, label)), 0, "{label}: the values say it all");
        }
    }

    #[test]
    fn another_order_of_the_values_is_a_change() {
        let before = chart(json!({}), vec![sold(json!({"First": 3, "Second": 5}))]);
        let turned = before.apply(&[sold(json!({"Second": 5, "First": 3}))]).unwrap().stage;
        let same = before.apply(&[sold(json!({"First": 3, "Second": 5}))]).unwrap().stage;
        assert!(!turned.looks_like(&before) && same.looks_like(&before));
        assert!(area(&turned, "sold Second").x < area(&turned, "sold First").x);
    }

    #[test]
    fn bars_with_long_labels_lie_down() {
        let label = "Waiting for somebody to answer the phone";
        let names: Vec<String> = (1..=7).map(|i| format!("{label} {i}")).collect();
        let values: serde_json::Map<_, _> = names.iter().map(|n| (n.clone(), json!(n.len()))).collect();
        let stage = chart(json!({}), vec![sold(Value::Object(values))]);
        let bars: Vec<Rect> = names.iter().map(|n| area(&stage, &format!("sold {n}"))).collect();
        assert!(bars.windows(2).all(|w| w[0].bottom() < w[1].y && w[0].x == w[1].x));
    }

    #[test]
    fn many_values_get_a_scale_instead_of_text() {
        let values = |n: usize| Value::Object((0..n).map(|i| (format!("d{i}"), json!(i + 1))).collect());
        let written = |n: usize| {
            let nodes = paint(&chart(json!({}), vec![sold(values(n))]));
            let bar = nodes.iter().find(|n| n.key == "sold d1").unwrap();
            bar.shapes.iter().any(|s| matches!(s, Shape::Text { .. }))
        };
        assert!(written(6) && !written(60));
    }

    #[test]
    fn a_line_never_swings_past_its_values() {
        let points = [[0.0, 0.0], [10.0, 0.0], [20.0, 100.0], [30.0, 100.0], [40.0, 20.0]];
        let curve = smooth(&points).unwrap();
        assert_eq!(curve.len(), 13);
        for (pair, piece) in points.windows(2).zip(curve.windows(4).step_by(3)) {
            let (low, high) = (pair[0][1].min(pair[1][1]), pair[0][1].max(pair[1][1]));
            assert!(piece.iter().all(|p| p[1] >= low && p[1] <= high), "{piece:?}");
        }
    }

    #[test]
    fn names_at_the_ends_of_lines_stay_apart() {
        let line = |id: &str, end: f64| json!({"kind": "series", "id": id, "as": "line", "title": id, "values": {"a": 1, "b": end}});
        let stage = chart(json!({}), vec![line("one", 5.0), line("two", 5.0), line("three", 5.1)]);
        let mut names = ["one", "two", "three"].map(|id| area(&stage, id));
        names.sort_by(|a, b| a.y.total_cmp(&b.y));
        assert!(names.windows(2).all(|w| !w[0].overlaps(&w[1])));
    }

    #[test]
    fn slices_of_a_donut_make_a_whole() {
        let mut rent = sold(json!({"Rent": 50, "Food": 30, "Fun": 20}));
        rent["as"] = json!("donut");
        let nodes = paint(&chart(json!({"unit": "€"}), vec![rent.clone()]));
        let sweeps = nodes.iter().flat_map(|n| &n.shapes).filter_map(|s| match s {
            Shape::Arc { sweep, .. } => Some(*sweep),
            _ => None,
        });
        assert!((sweeps.sum::<f32>() - TAU).abs() < 0.001);
        let goal = json!({"kind": "goal", "value": 3});
        let error = chart(json!({}), vec![rent]).apply(&[goal]).unwrap_err();
        assert!(error.contains("donut has no axes"), "{error}");
    }

    #[test]
    fn remarks_and_highlights_must_mean_a_label() {
        let stage = chart(json!({}), vec![sold(json!({"Jan": 50, "Feb": 100}))]);
        let error = stage.apply(&[json!({"kind": "note", "on": "March", "text": "x"})]).unwrap_err();
        assert!(error.contains("the labels are `Jan`, `Feb`"), "{error}");
        assert!(stage.apply(&[json!({"op": "set", "id": "sold", "highlight": "Mar"})]).is_err());
        let after = stage.apply(&[json!({"op": "set", "id": "sold", "highlight": "Jan"})]).unwrap().stage;
        let fill = |key: &str| match &node(&after, key).shapes[0] {
            Shape::Rect { fill, .. } => fill.clone().unwrap(),
            _ => panic!("not a bar"),
        };
        assert_eq!([fill("sold Jan"), fill("sold Feb")], ["sky", "sky/32"]);
    }

    #[test]
    fn a_crowded_stack_has_a_scale_when_its_values_are_not_written() {
        // Long labels lay the bars on their side.
        for name in ["m", "DepartmentName"] {
            for count in [2, 8, 9, 12, 30] {
                let label = |i: usize| (format!("{name}{i}"), json!(10 + i));
                let values: serde_json::Map<String, Value> = (0..count).map(label).collect();
                let bars = ["a", "b", "c"].map(|id| json!({"kind": "series", "id": id, "title": id, "values": values}));
                let stage = chart(json!({"stack": "yes"}), bars.to_vec());
                let texts = |key: &str| {
                    let is_text = |s: &&Shape| matches!(s, Shape::Text { .. });
                    node(&stage, key).shapes.iter().filter(is_text).count()
                };
                let every = (0..count).all(|i| texts(&format!("a {name}{i}")) == 1);
                assert!(texts(" scale") > 2 || every, "no number can be read of {count} {name}");
            }
        }
    }

    #[test]
    fn a_line_without_values_still_has_its_name() {
        let line =
            |id: &str, values: Value| json!({"kind": "series", "id": id, "title": id, "as": "line", "values": values});
        let stage = chart(json!({}), vec![line("one", json!({"a": 1, "b": 2})), line("two", json!({}))]);
        assert!(!node(&stage, "two").shapes.is_empty());
    }

    #[test]
    fn a_saved_chart_with_too_many_values_is_refused() {
        let values: serde_json::Map<String, Value> = (0..=MAX_VALUES).map(|i| (format!("v{i}"), json!(i))).collect();
        let stage = chart(json!({}), vec![sold(json!({"Jan": 50}))]);
        let mut surface = stage.surfaces[0].clone();
        surface.things[0].props.insert("values".into(), values.into());
        assert!(Chart.settle(&mut surface).unwrap_err().contains("more than"));
    }

    #[test]
    fn numbers_read_like_people_write_them() {
        let one = |value: f64, unit| Digits::for_all([value].into_iter()).write(value, unit);
        assert_eq!(one(1234567.0, "€"), "€1.23M");
        assert_eq!(one(12400.0, "km"), "12,400 km");
        assert_eq!(one(-3.5, "%"), "−3.5%");
        assert_eq!(one(0.1 + 0.2, ""), "0.3");
        assert_eq!([one(0.0, ""), one(0.001, ""), one(1.5e-9, ""), one(2e12, "")], ["0", "0.001", "1.5e-9", "2T"]);
    }

    #[test]
    fn numbers_that_differ_read_differently() {
        let all = |values: &[f64]| {
            let digits = Digits::for_all(values.iter().copied());
            values.iter().map(|v| digits.write(*v, "")).collect::<Vec<_>>()
        };
        assert_eq!(all(&[0.001, -0.001]), ["0.001", "−0.001"]);
        assert_eq!(all(&[1_000_000.0, 1_001_000.0]), ["1M", "1.001M"]);
        assert_eq!(all(&[1e9, 1e9 + 1.0]), ["1,000,000,000", "1,000,000,001"]);
        assert_eq!(all(&[0.3, 0.1 + 0.2]), ["0.3", "0.3"]);
        let texts = |stage: &Stage| {
            let shapes = node(stage, " scale").shapes;
            shapes
                .into_iter()
                .filter_map(|s| if let Shape::Text { lines, .. } = s { Some(lines) } else { None })
                .flatten()
                .collect::<Vec<_>>()
        };
        for (low, high) in [(-0.001, 0.003), (1e9, 1e9 + 1.0), (1e12, 1e12 + 1.0), (1000.0000001, 1000.0000002)] {
            let line = |id: &str| json!({"kind": "series", "id": id, "as": "line", "values": {"a": low, "b": high}});
            let mut ticks = texts(&chart(json!({}), vec![line("one"), line("two")]));
            let count = ticks.len();
            ticks.dedup();
            assert!(count > 3 && ticks.len() == count, "{ticks:?}");
        }
    }

    #[test]
    fn labels_keep_an_order_that_suits_every_series() {
        let order = |series: &[&[&'static str]]| {
            labels(&series.iter().map(|labels| labels.iter().map(|l| (*l, 1.0)).collect()).collect::<Vec<_>>())
                .join(" ")
        };
        assert_eq!(order(&[&["Jan", "Mar"], &["Jan", "Feb", "Mar"]]), "Jan Feb Mar");
        assert_eq!(order(&[&["Jan", "Mar"], &["Feb"], &["Jan", "Feb", "Mar"]]), "Jan Feb Mar");
        assert_eq!(order(&[&["1", "3"], &["2", "10"]]), "1 2 3 10");
        assert_eq!(order(&[&["3", "2", "1"]]), "3 2 1");
        // They contradict each other, so every label is still there once.
        assert_eq!(order(&[&["a", "b"], &["b", "a", "c"]]), "a b c");
    }

    #[test]
    fn every_node_has_a_key_of_its_own() {
        let keys = |stage: &Stage| {
            let mut keys: Vec<_> = paint(stage).into_iter().map(|n| n.key).collect();
            let count = keys.len();
            keys.sort();
            keys.dedup();
            assert_eq!(keys.len(), count, "{keys:?}");
        };
        let line = |id: &str, values: Value| json!({"kind": "series", "id": id, "as": "area", "values": values});
        keys(&chart(
            json!({}),
            vec![line("a", json!({"scale": 0, "line": 10, "area": 5})), line("line", json!({"a": 3}))],
        ));
        let donut = |id: &str| json!({"kind": "series", "id": id, "as": "donut", "values": {"x": 1, "y": 2}});
        keys(&chart(
            json!({}),
            vec![donut("a"), donut("b"), json!({"kind": "note", "id": "n", "on": "x", "text": "both"})],
        ));
    }

    #[test]
    fn crowded_bars_keep_a_width() {
        let values: serde_json::Map<_, _> = (0..100).map(|i| (format!("d{i}"), json!(i + 1))).collect();
        let more = json!({"kind": "series", "id": "more", "values": values});
        let stage = chart(json!({}), vec![sold(Value::Object(values.clone())), more]);
        assert!(area(&stage, "sold d5").w > 1.0 && area(&stage, "sold d5").right() <= area(&stage, "more d5").x);
    }

    #[test]
    fn written_values_and_labels_do_not_overlap() {
        let texts = |stage: &Stage| {
            let mut all: Vec<Rect> = Vec::new();
            for node in paint(stage) {
                for shape in &node.shapes {
                    if let Shape::Text { at, lines, size, .. } = shape {
                        let wide = lines.iter().map(|l| text::width(l, VALUE)).fold(0.0, f32::max);
                        all.push(Rect::new(node.at[0] + at[0] - wide / 2.0, node.at[1] + at[1], wide, *size));
                    }
                }
            }
            all
        };
        let stage = chart(json!({}), vec![sold(json!({"Jan": -10, "Feb": 15}))]);
        let all = texts(&stage);
        // The name in the legend is not centred, so only what stands below the plot counts.
        let below: Vec<_> = all.iter().filter(|r| r.y > HIGH * 0.5).collect();
        assert!(below.len() >= 3);
        for (i, a) in below.iter().enumerate() {
            assert!(below[i + 1..].iter().all(|b| !a.overlaps(b)), "{below:?}");
        }
        let mut line = sold(json!({"0": 100, "1": 100, "1000": 110}));
        line["as"] = json!("line");
        assert!(!node(&chart(json!({}), vec![line]), "sold 0").shapes.iter().any(|s| matches!(s, Shape::Text { .. })));
    }

    #[test]
    fn a_stack_shows_a_scale_for_what_it_has_no_room_to_write() {
        let two = |small: f64| {
            let more = json!({"kind": "series", "id": "more", "values": {"Jan": small, "Feb": 40}});
            chart(json!({"stack": "yes"}), vec![sold(json!({"Jan": 100, "Feb": 50})), more])
        };
        let lines = |stage: &Stage| node(stage, " scale").shapes.len();
        assert!(lines(&two(1.0)) > 4 && lines(&two(30.0)) == 1);
        // Nothing takes no room from what it stands on.
        let stage = two(0.0);
        assert!(area(&stage, "more Jan").bottom() <= area(&stage, "sold Jan").y + 0.1);
        let line = json!({"kind": "series", "id": "line", "as": "line", "values": {"Jan": 12, "Feb": 100}});
        let note = json!({"kind": "note", "id": "why", "on": "Jan", "text": "x"});
        let more = json!({"kind": "series", "id": "more", "values": {"Jan": 5}});
        let stage = chart(json!({"stack": "yes"}), vec![sold(json!({"Jan": 10})), more, line, note]);
        let foot = node(&stage, "why").shapes.iter().find_map(|s| match s {
            Shape::Curve { points, .. } => Some(points[3][1]),
            _ => None,
        });
        let top = area(&stage, "more Jan").y;
        assert!((node(&stage, "why").at[1] + foot.unwrap() + 10.0 - top).abs() < 4.0);
    }

    #[test]
    fn lines_run_in_front_of_bars_and_areas_behind_them() {
        let area = json!({"kind": "series", "id": "area", "as": "area", "values": {"a": 2, "b": 2}});
        let nodes = paint(&chart(json!({}), vec![sold(json!({"a": 5, "b": 5})), area]));
        let place = |key: &str| nodes.iter().position(|n| n.key == key).unwrap();
        assert!(place(" area area") < place("sold a") && place("sold b") < place(" line area"));
    }

    #[test]
    fn a_chart_has_a_limit_and_stays_quick() {
        let values = |from: usize| Value::Object((from..from + 400).map(|i| (i.to_string(), json!(i))).collect());
        let stage = chart(json!({}), vec![sold(values(0))]);
        let error = stage.apply(&[json!({"op": "set", "id": "sold", "values": {"one more": 1}})]).unwrap_err();
        assert!(error.contains("would have 401 values; it can have 400"), "{error}");
        assert!(stage.apply(&[json!({"op": "set", "id": "sold", "values": {"0": null, "one more": 1}})]).is_ok());
        let error = stage.apply(&[json!({"kind": "goal", "value": 1e16})]).unwrap_err();
        assert!(error.contains("between -1e15 and 1e15"), "{error}");
    }

    #[test]
    fn a_value_under_a_dip_keeps_clear_of_the_labels() {
        let mut line = sold(json!({"January": 12, "February": 0, "March": 20}));
        line["as"] = json!("line");
        let stage = chart(json!({}), vec![line]);
        let low = node(&stage, "sold February");
        let Some(Shape::Text { at, .. }) = low.shapes.last() else { panic!("no value") };
        assert!(low.at[1] + at[1] + VALUE.size * LEADING <= node(&stage, " label February").at[1]);
    }

    /// Whether the bars of a chart lie, as they do when the labels are too long to stand side by side.
    fn lies(stage: &Stage, label: &str) -> bool {
        let bar = node(stage, &format!("sold {label}"));
        bar.enter == Enter::Reach
    }

    const LONG_NAME: &str = "Waiting for somebody to answer the phone in";

    #[test]
    fn notes_about_one_label_keep_clear_of_each_other_and_of_the_value() {
        for (look, name) in [("donut", "March".to_owned()), ("bar", format!("{LONG_NAME} March"))] {
            for goal in [40, 4000] {
                let mut sold =
                    sold(json!({&name: 10, format!("{LONG_NAME} April"): 1000, format!("{LONG_NAME} May"): 500}));
                sold["as"] = json!(look);
                let note = |id: &str| json!({"kind": "note", "id": id, "on": name, "text": "a remark"});
                let mut things = vec![sold, note("a"), note("b")];
                if look == "bar" {
                    things.push(json!({"kind": "goal", "value": goal}));
                }
                let stage = chart(json!({}), things);
                assert_eq!(lies(&stage, &name), look == "bar");
                let [value, a, b] = [format!("sold {name}"), "a".into(), "b".into()].map(|key| {
                    let node = node(&stage, &key);
                    moved(node.shapes.iter().rev().find_map(text_area).unwrap(), node.at)
                });
                assert!(!a.overlaps(&b) && !value.overlaps(&a), "{look}: {value:?} {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn everything_that_is_written_is_in_view() {
        for name in ["", LONG_NAME] {
            let values =
                json!({format!("{name} March"): 10, format!("{name} April"): 1_000_000, format!("{name} May"): 5});
            let stage = chart(json!({}), vec![sold(values)]);
            assert_eq!(lies(&stage, &format!("{name} April")), !name.is_empty());
            let Scene { bounds, nodes, .. } = Chart.paint(stage.current().unwrap());
            for node in nodes {
                for area in node.shapes.iter().filter_map(text_area).map(|area| moved(area, node.at)) {
                    let bounds = bounds.grow(0.01);
                    assert!(area.x >= bounds.x && area.right() <= bounds.right() && area.y >= bounds.y, "{area:?}");
                }
            }
        }
    }

    #[test]
    fn no_goal_runs_through_how_a_note_on_a_lying_bar_begins() {
        let label = format!("{LONG_NAME} May");
        for value in 97..130 {
            let values = json!({&label: 96, format!("{LONG_NAME} June"): 60});
            let goal = json!({"kind": "goal", "id": "g", "value": value});
            let note = json!({"kind": "note", "id": "n", "on": label, "text": "The best one"});
            let stage = chart(json!({}), vec![sold(values), goal, note]);
            assert!(lies(&stage, &label));
            let (line, words) = (node(&stage, "g").at[0], node(&stage, "n").at[0]);
            assert!(!(words - 3.0..words + 50.0).contains(&line), "{value}: {line} {words}");
        }
    }

    #[test]
    fn no_goal_runs_through_a_written_value() {
        // Bars with and without room for their values, and goals close above them; up, down and lying.
        for (sign, name) in [(1, ""), (-1, ""), (1, LONG_NAME), (-1, LONG_NAME)] {
            let labels = ["May", "June", "July"].map(|month| format!("{name} {month}"));
            let values: serde_json::Map<_, _> =
                labels.iter().cloned().zip([96, 4, 60].map(|v| json!(v * sign))).collect();
            let goals = [("a", 100), ("b", 8), ("c", 14)]
                .map(|(id, value)| json!({"kind": "goal", "id": id, "value": value * sign}));
            let stage = chart(json!({}), [vec![sold(values.into())], goals.to_vec()].concat());
            let lying = lies(&stage, &labels[0]);
            assert_eq!(lying, !name.is_empty());
            let across = usize::from(!lying);
            let lines = ["a", "b", "c"].map(|id| node(&stage, id).at[across]);
            for label in &labels {
                let bar = node(&stage, &format!("sold {label}"));
                let area = moved(bar.shapes.iter().find_map(text_area).unwrap(), bar.at);
                let (from, to) = if lying { (area.x, area.right()) } else { (area.y, area.bottom()) };
                assert!(lines.iter().all(|l| *l < from || *l > to), "{label} {sign}: {from} {to} {lines:?}");
            }
        }
    }

    #[test]
    fn a_chart_without_values_still_shows_its_things() {
        let goal = json!({"kind": "goal", "id": "g", "value": 3, "title": "Target"});
        let stage = chart(json!({}), vec![sold(json!({"x": 5})), goal]);
        let stage = stage.apply(&[json!({"op": "set", "id": "sold", "values": {"x": null}})]).unwrap().stage;
        assert_eq!(paint(&stage).iter().filter_map(|n| n.n).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn odd_numbers_do_no_harm() {
        for values in [
            json!({}),
            json!({"a": 0}),
            json!({"a": 0, "b": 0}),
            json!({"a": 1e15, "b": -1e15}),
            json!({"a": 1e-9}),
            json!({"a": 5e-324, "b": 0}),
            json!({"-1e308": 1, "1e308": 2}),
            json!({"a": 1e15, "b": 999999999999999i64}),
        ] {
            for look in ["bar", "line", "area", "donut"] {
                if look == "donut" && values.to_string().contains('-') && values.to_string().len() > 20 {
                    continue;
                }
                let mut series = sold(values.clone());
                series["as"] = json!(look);
                let scene = Chart.paint(chart(json!({}), vec![series]).current().unwrap());
                let text = serde_json::to_string(&scene).unwrap();
                assert!(!text.contains("null"), "{look} of {values} has a number that is none: {text}");
            }
        }
    }
}
