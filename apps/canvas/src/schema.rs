//! What a kind of thing may say about itself. One description validates edits, words the error messages and writes the
//! assistant's guide, so the three cannot disagree.

use serde_json::{Map, Value, json};

use crate::path;

/// Palette names the painter knows in every theme.
pub const COLORS: &[&str] = &["ink", "rose", "coral", "amber", "leaf", "teal", "sky", "violet", "orchid"];

/// What a field holds.
#[derive(Clone, Copy, Debug)]
pub enum Type {
    Text,
    Color,
    /// One other thing on the same surface. Removing that thing removes this one.
    Ref,
    /// Several other things on the same surface. Removed things drop out of the list.
    Refs,
    Choice(&'static [&'static str]),
    /// A point, or a place described by its neighbours.
    Place,
    Number,
    /// A point in space, or a place there described by its neighbours.
    Spot,
    /// A thing, or a point in space. Removing the thing removes this one.
    End,
    /// At least two points in space.
    Points,
    /// A width, a height and a depth, or one number for all three.
    Extent,
    /// A width and a height.
    Size,
    /// SVG path data.
    Outline,
    /// How many of something.
    Count,
    /// A list of words that are not ids. One word may stand alone.
    Texts,
    /// Numbers by label, in the order given. Given again, it changes the labels it names, and `null` removes one.
    Values,
    /// A picture the canvas keeps, by its hash.
    Picture,
}

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub name: &'static str,
    pub kind: Type,
    pub required: bool,
    /// Shown to the assistant where the name does not explain itself.
    pub about: &'static str,
    /// Taken like any other, and left out of the guide: a tool fills it, never the assistant by itself.
    pub unsaid: bool,
}

impl Field {
    pub const fn new(name: &'static str, kind: Type) -> Self {
        Self { name, kind, required: false, about: "", unsaid: false }
    }

    pub const fn unsaid(mut self) -> Self {
        self.unsaid = true;
        self
    }

    pub const fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub const fn about(mut self, about: &'static str) -> Self {
        self.about = about;
        self
    }

    fn guide(&self) -> String {
        let mut text = self.name.to_owned();
        if self.required {
            text.push('*');
        }
        if let Type::Choice(names) = self.kind {
            text += &format!(" ({})", names.join("|"));
        }
        if !self.about.is_empty() {
            text += &format!(" ({})", self.about);
        }
        text
    }
}

/// A kind of thing a module can show.
#[derive(Clone, Copy, Debug)]
pub struct Kind {
    pub name: &'static str,
    pub about: &'static str,
    pub fields: &'static [Field],
}

impl Kind {
    /// One line for the assistant's guide.
    pub fn guide(&self) -> String {
        format!("{}: {}. Fields: {}", self.name, self.about, describe(self.fields))
    }
}

/// The fields in one line, for the assistant's guide.
pub fn describe(fields: &[Field]) -> String {
    fields.iter().filter(|field| !field.unsaid).map(Field::guide).collect::<Vec<_>>().join(", ")
}

/// Checks `given` against `fields` and merges it into `into`. `null` removes a field.
pub fn merge(
    owner: &str,
    fields: &[Field],
    given: &Map<String, Value>,
    into: &mut Map<String, Value>,
) -> Result<(), String> {
    for (name, value) in given {
        let field = fields.iter().find(|f| f.name == name).ok_or_else(|| {
            let known: Vec<_> = fields.iter().map(|f| f.name).collect();
            format!("{owner} has no field `{name}`; it has {}", known.join(", "))
        })?;
        if value.is_null() {
            into.shift_remove(name);
        } else {
            let mut value = check(field.kind, value)
                .map_err(|expected| format!("`{name}` of {owner} must be {expected}, not {value}"))?;
            if let (Type::Values, Value::Object(changes)) = (field.kind, &mut value) {
                let mut all = into.get(name).and_then(Value::as_object).cloned().unwrap_or_default();
                all.append(changes);
                all.retain(|_, v| !v.is_null());
                if all.len() > MAX_VALUES {
                    return Err(format!(
                        "`{name}` of {owner} would have {} values; it can have {MAX_VALUES}",
                        all.len()
                    ));
                }
                value = Value::Object(all);
            }
            into.insert(name.clone(), value);
        }
    }
    match fields.iter().find(|f| f.required && !into.contains_key(f.name)) {
        Some(missing) => Err(format!("{owner} needs `{}`", missing.name)),
        None => Ok(()),
    }
}

/// The value in its stored form, or a description of what was expected.
fn check(kind: Type, value: &Value) -> Result<Value, String> {
    match kind {
        Type::Text => match value {
            Value::String(_) => Ok(value.clone()),
            Value::Number(n) => Ok(json!(n.to_string())),
            _ => Err("text".into()),
        },
        Type::Color => {
            let color = value.as_str().unwrap_or_default().to_lowercase();
            let hex = color.strip_prefix('#').is_some_and(|h| h.len() == 6 && h.chars().all(|c| c.is_ascii_hexdigit()));
            if hex || COLORS.contains(&color.as_str()) {
                return Ok(json!(color));
            }
            Err(format!("one of {} or #rrggbb", COLORS.join(", ")))
        }
        Type::Ref => value.as_str().map(|s| json!(s)).ok_or_else(|| "the id or #number of a thing".into()),
        Type::Refs => match value {
            Value::String(_) => Ok(json!([value])),
            Value::Array(items) if items.iter().all(Value::is_string) => Ok(value.clone()),
            _ => Err("a list of ids or #numbers".into()),
        },
        Type::Choice(names) => match value.as_str() {
            Some(name) if names.contains(&name) => Ok(value.clone()),
            _ => Err(format!("one of {}", names.join(", "))),
        },
        Type::Number => amount(value).ok_or_else(|| "a number between -1e15 and 1e15".into()),
        Type::Size => {
            let sides = value.as_array().filter(|s| s.len() == 2);
            let fits = |s: &Value| s.as_f64().is_some_and(|n| (1.0..=10_000.0).contains(&n));
            sides
                .filter(|s| s.iter().all(fits))
                .map(|s| json!(s))
                .ok_or_else(|| "[width, height], each from 1 to 10000".into())
        }
        Type::Extent => {
            extent(Some(value)).map(|_| value.clone()).ok_or_else(|| "a size above 0, or [width, height, depth]".into())
        }
        Type::Spot => Spot::parse(value).map(|_| value.clone()).ok_or_else(|| Spot::EXPECTED.into()),
        Type::End if value.is_string() => Ok(value.clone()),
        Type::End => point(value).map(|_| value.clone()).ok_or_else(|| "the id of a thing or [x, y, z]".into()),
        Type::Points => points(value)
            .map(|_| value.clone())
            .ok_or_else(|| format!("a list of 2 to {MAX_VALUES} points such as [[0, 0, 0], [1, 2, 0]]")),
        Type::Outline => match value.as_str().and_then(path::parse) {
            Some(_) => Ok(value.clone()),
            None => Err("SVG path data such as \"M10 80 L60 20 Q90 0 120 80 Z\"".into()),
        },
        Type::Count => amount(value)
            .filter(|n| n.as_u64().is_some_and(|n| n < 1000))
            .ok_or_else(|| "a whole number from 0 to 999".into()),
        Type::Texts => match value {
            Value::String(_) => Ok(json!([value])),
            Value::Array(items) if items.iter().all(Value::is_string) => Ok(value.clone()),
            _ => Err("a list of texts".into()),
        },
        Type::Values => {
            let values = value.as_object().filter(|v| v.len() <= MAX_VALUES).map(|values| {
                let checked = values.iter().map(|(label, v)| match v {
                    Value::Null => Some((label.clone(), Value::Null)),
                    v => amount(v).map(|n| (label.clone(), n)),
                });
                checked.collect::<Option<Map<_, _>>>()
            });
            let expected = || {
                format!(
                    "an object such as {{\"Jan\": 12, \"Feb\": 8.5}} with at most {MAX_VALUES} numbers between -1e15 and 1e15"
                )
            };
            values.flatten().map(Value::Object).ok_or_else(expected)
        }
        // Asked only when an edit names one. A saved drawing opens even if a picture's file is gone.
        Type::Picture => match value.as_str().filter(|hash| crate::assets::store().picture(hash).is_some()) {
            Some(_) => Ok(value.clone()),
            None => Err("the hash of a picture that is on the canvas".into()),
        },
        Type::Place => match Place::parse(value) {
            Some(_) => Ok(value.clone()),
            None => Err(Place::EXPECTED.into()),
        },
    }
}

/// More than this cannot be told apart on a screen.
pub const MAX_VALUES: usize = 400;

/// A number, also if it was written as text. Whole numbers stay whole, so they read the same everywhere.
fn amount(value: &Value) -> Option<Value> {
    let number = value.as_f64().or_else(|| value.as_str()?.trim().parse().ok()).filter(|n| n.abs() <= 1e15)?;
    Some(if number.fract() == 0.0 { json!(number as i64) } else { json!(number) })
}

/// Where something should go.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Point([f32; 2]),
    /// Beside another thing, in the direction of the unit vector.
    Beside(String, [f32; 2]),
    Between(String, String),
}

impl Place {
    const EXPECTED: &str =
        "[x, y] or a place such as \"right of a\", \"left of a\", \"above a\", \"below a\" or \"between a and b\"";

    pub fn parse(value: &Value) -> Option<Self> {
        if let Some(point) = value.as_array() {
            let [x, y] = point.as_slice() else { return None };
            return Some(Place::Point([number(x)?, number(y)?]));
        }
        let words: Vec<_> = value.as_str()?.split_whitespace().collect();
        let beside = |id: &str, direction| Some(Place::Beside(id.to_owned(), direction));
        match words.as_slice() {
            ["right", "of", id] => beside(id, [1.0, 0.0]),
            ["left", "of", id] => beside(id, [-1.0, 0.0]),
            ["above", id] => beside(id, [0.0, -1.0]),
            ["below" | "under", id] => beside(id, [0.0, 1.0]),
            ["between", a, "and", b] => Some(Place::Between((*a).to_owned(), (*b).to_owned())),
            _ => None,
        }
    }

    /// The things this place is described by.
    pub fn neighbours(&self) -> Vec<&str> {
        match self {
            Place::Point(_) => vec![],
            Place::Beside(id, _) => vec![id],
            Place::Between(a, b) => vec![a, b],
        }
    }
}

/// Where something should go in space.
#[derive(Clone, Debug, PartialEq)]
pub enum Spot {
    Point([f64; 3]),
    Beside(String, Direction),
    Between(String, String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Direction {
    words: &'static str,
    pub way: [f64; 3],
    /// Whether there is a gap between the two.
    pub air: bool,
}

const fn direction(words: &'static str, way: [f64; 3], air: bool) -> Direction {
    Direction { words, way, air }
}

const DIRECTIONS: &[Direction] = &[
    direction("on", [0.0, 1.0, 0.0], false),
    direction("above", [0.0, 1.0, 0.0], true),
    direction("below", [0.0, -1.0, 0.0], true),
    direction("under", [0.0, -1.0, 0.0], false),
    direction("right of", [1.0, 0.0, 0.0], true),
    direction("left of", [-1.0, 0.0, 0.0], true),
    direction("behind", [0.0, 0.0, -1.0], true),
    direction("in front of", [0.0, 0.0, 1.0], true),
    direction("inside", [0.0, 0.0, 0.0], false),
];

impl Spot {
    const EXPECTED: &str = "[x, y, z] or a place such as \"on a\", \"above a\", \"below a\", \"left of a\", \"right of a\", \"behind a\", \"in front of a\", \"inside a\" or \"between a and b\"";

    pub fn parse(value: &Value) -> Option<Self> {
        let Some(words) = value.as_str() else { return point(value).map(Spot::Point) };
        let words: Vec<_> = words.split_whitespace().collect();
        if let ["between", a, "and", b] = words.as_slice() {
            return Some(Spot::Between((*a).to_owned(), (*b).to_owned()));
        }
        let (id, way) = words.split_last()?;
        let way = way.join(" ");
        DIRECTIONS.iter().find(|d| d.words == way).map(|d| Spot::Beside((*id).to_owned(), *d))
    }

    /// The things this place is described by.
    pub fn neighbours(&self) -> Vec<&str> {
        match self {
            Spot::Point(_) => vec![],
            Spot::Beside(id, _) => vec![id],
            Spot::Between(a, b) => vec![a, b],
        }
    }

    /// The same place with other names for its neighbours.
    pub fn renamed(&self, name: impl Fn(&str) -> Result<String, String>) -> Result<Value, String> {
        Ok(match self {
            Spot::Point(point) => json!(point),
            Spot::Beside(id, direction) => json!(format!("{} {}", direction.words, name(id)?)),
            Spot::Between(a, b) => json!(format!("between {} and {}", name(a)?, name(b)?)),
        })
    }
}

/// How far from the origin things in space can be. This is far more than a picture shows at once, so that a model can keep
/// the unit of its subject.
pub const FAR: f64 = 1e6;
/// The smallest size in space.
pub const TINY: f64 = 1e-4;

/// A point in space.
pub fn point(value: &Value) -> Option<[f64; 3]> {
    let coordinate = |value: &Value| value.as_f64().filter(|n| n.abs() <= FAR);
    let [x, y, z] = value.as_array()?.as_slice() else { return None };
    Some([coordinate(x)?, coordinate(y)?, coordinate(z)?])
}

pub fn points(value: &Value) -> Option<Vec<[f64; 3]>> {
    let points = value.as_array().filter(|p| (2..=MAX_VALUES).contains(&p.len()))?;
    points.iter().map(point).collect()
}

/// A size in space.
pub fn extent(value: Option<&Value>) -> Option<[f64; 3]> {
    let value = value?;
    let size = point(value).or_else(|| value.as_f64().map(|n| [n; 3]))?;
    size.iter().all(|n| (TINY..=FAR).contains(n)).then_some(size)
}

/// A coordinate that is finite and small enough to stay meaningful as `f32`.
fn number(value: &Value) -> Option<f32> {
    value.as_f64().filter(|n| n.abs() <= 1e6).map(|n| n as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIELDS: &[Field] = &[
        Field::new("title", Type::Text).required(),
        Field::new("color", Type::Color),
        Field::new("size", Type::Choice(&["small", "large"])),
    ];

    fn merged(given: Value) -> Result<Map<String, Value>, String> {
        let mut into = Map::new();
        merge("card `a`", FIELDS, given.as_object().unwrap(), &mut into).map(|()| into)
    }

    #[test]
    fn errors_say_what_would_have_worked() {
        assert_eq!(
            merged(json!({"titel": "x"})).unwrap_err(),
            "card `a` has no field `titel`; it has title, color, size"
        );
        assert_eq!(merged(json!({"color": "rose"})).unwrap_err(), "card `a` needs `title`");
        assert_eq!(
            merged(json!({"title": "x", "size": "huge"})).unwrap_err(),
            "`size` of card `a` must be one of small, large, not \"huge\""
        );
        assert!(merged(json!({"title": "x", "color": "#12345"})).unwrap_err().contains("or #rrggbb"));
    }

    #[test]
    fn values_are_stored_in_one_form() {
        let props = merged(json!({"title": 2027, "color": "Rose"})).unwrap();
        assert_eq!(Value::Object(props), json!({"title": "2027", "color": "rose"}));
    }

    #[test]
    fn null_removes_an_optional_field_but_not_a_required_one() {
        let mut props = merged(json!({"title": "x", "color": "sky"})).unwrap();
        merge("card `a`", FIELDS, json!({"color": null}).as_object().unwrap(), &mut props).unwrap();
        assert!(!props.contains_key("color"));
        assert!(merge("card `a`", FIELDS, json!({"title": null}).as_object().unwrap(), &mut props).is_err());
    }

    #[test]
    fn values_change_label_by_label() {
        const FIELDS: &[Field] = &[Field::new("values", Type::Values)];
        let mut props = Map::new();
        let mut set = |values: Value| {
            merge("series `s`", FIELDS, json!({"values": values}).as_object().unwrap(), &mut props)?;
            Ok::<_, String>(props["values"].to_string())
        };
        assert_eq!(set(json!({"Jan": 1, "Feb": "2.5", "Mar": 3.0})).unwrap(), r#"{"Jan":1,"Feb":2.5,"Mar":3}"#);
        assert_eq!(set(json!({"Feb": 4, "Jan": null, "Apr": 5})).unwrap(), r#"{"Feb":4,"Mar":3,"Apr":5}"#);
        assert!(set(json!({"Jan": "many"})).unwrap_err().contains("must be an object such as"));
        assert!(set(json!([1, 2])).is_err());
    }

    #[test]
    fn places_read_like_speech() {
        assert_eq!(Place::parse(&json!("right of a")), Some(Place::Beside("a".into(), [1.0, 0.0])));
        assert_eq!(Place::parse(&json!("between #1 and #2")), Some(Place::Between("#1".into(), "#2".into())));
        assert_eq!(Place::parse(&json!([4, 5.5])), Some(Place::Point([4.0, 5.5])));
        for wrong in [json!("somewhere"), json!([1]), json!([1e300, 0]), json!("right of")] {
            assert_eq!(Place::parse(&wrong), None, "{wrong}");
        }
    }
}
