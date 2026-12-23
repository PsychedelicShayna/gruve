//! Outlines written as SVG path data, which assistants know well, turned into chains of cubic curves.

/// A line drawn without lifting the pen: a start point, then two handles and an end point for each segment.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub points: Vec<[f32; 2]>,
    pub closed: bool,
}

/// The largest coordinate.
pub const FARTHEST: f32 = 1e5;

/// More than this is not a sketch.
const MAX_SEGMENTS: usize = 1500;

/// Reads path data, or returns nothing if it is not valid or draws nothing.
pub fn parse(data: &str) -> Option<Vec<Stroke>> {
    let mut reader = Reader { rest: data.trim() };
    let mut strokes: Vec<Stroke> = Vec::new();
    let mut segments = 0;
    let (mut at, mut start) = ([0.0f32; 2], [0.0f32; 2]);
    // The last handle, which the smooth commands S and T mirror.
    let (mut cubic, mut quadratic) = (None, None);
    let mut command = None;
    while !reader.rest.is_empty() {
        let letter = reader.command();
        let repeated = letter.is_none();
        command = letter.or(command);
        let mut current = command?;
        if repeated {
            // Further points after a move are lines.
            current = match current {
                'M' => 'L',
                'm' => 'l',
                'Z' | 'z' => return None,
                other => other,
            };
        }
        let base = if current.is_ascii_lowercase() { at } else { [0.0; 2] };
        let current = current.to_ascii_uppercase();
        if strokes.is_empty() && current != 'M' {
            return None;
        }
        let (last_cubic, last_quadratic) = (cubic.take(), quadratic.take());
        let mut pieces: Vec<[[f32; 2]; 3]> = Vec::new();
        match current {
            'M' => {
                at = reader.point(base)?;
                start = at;
                strokes.push(Stroke { points: vec![at], closed: false });
                continue;
            }
            'Z' => {
                if at != start {
                    pieces.push(line(at, start));
                }
                strokes.last_mut()?.closed = true;
            }
            'L' => pieces.push(line(at, reader.point(base)?)),
            'H' => pieces.push(line(at, [base[0] + reader.number()?, at[1]])),
            'V' => pieces.push(line(at, [at[0], base[1] + reader.number()?])),
            'C' | 'S' => {
                let first = if current == 'C' { reader.point(base)? } else { mirrored(last_cubic, at) };
                let (second, end) = (reader.point(base)?, reader.point(base)?);
                cubic = Some(second);
                pieces.push([first, second, end]);
            }
            'Q' | 'T' => {
                let handle = if current == 'Q' { reader.point(base)? } else { mirrored(last_quadratic, at) };
                let end = reader.point(base)?;
                quadratic = Some(handle);
                pieces.push([towards(at, handle, 2.0 / 3.0), towards(end, handle, 2.0 / 3.0), end]);
            }
            'A' => {
                let radii = [reader.number()?.abs(), reader.number()?.abs()];
                let turn = reader.number()?.to_radians();
                let (large, sweep) = (reader.flag()?, reader.flag()?);
                pieces = arc(at, radii, turn, large, sweep, reader.point(base)?);
            }
            _ => return None,
        }
        segments += pieces.len();
        if segments > MAX_SEGMENTS {
            return None;
        }
        // After closing, drawing goes on from the start with a new stroke.
        if strokes.last()?.closed && current != 'Z' {
            strokes.push(Stroke { points: vec![at], closed: false });
        }
        for piece in pieces {
            at = piece[2];
            strokes.last_mut()?.points.extend(piece);
        }
        if current == 'Z' {
            at = start;
        }
    }
    strokes.retain(|s| s.points.len() > 1);
    let drawable = strokes.iter().flat_map(|s| &s.points).flatten().all(|v| v.abs() <= FARTHEST);
    (!strokes.is_empty() && drawable).then_some(strokes)
}

/// The same path data drawn elsewhere. Only absolute coordinates change, so it stays as short and readable as it was.
/// The way is rounded to tenths, which are finer than any pen, and not the coordinates, so the shape stays the same.
pub fn moved(data: &str, by: [f32; 2]) -> Option<String> {
    let mut reader = Reader { rest: data.trim() };
    let mut text = String::new();
    let by = by.map(|v| (f64::from(v) * 10.0).round() / 10.0);
    let write = |text: &mut String, number: f32, by: f64| {
        *text += &match by {
            0.0 => format!(" {number}"),
            _ => format!(" {}", ((f64::from(number) + by) * 1000.0).round() / 1000.0),
        }
    };
    let mut command = None;
    while !reader.rest.is_empty() {
        let first = text.is_empty();
        match reader.command() {
            // The first move is always absolute, however it is written.
            Some(letter) => {
                command = Some(letter);
                text.push(if first { letter.to_ascii_uppercase() } else { letter });
            }
            // What follows it without a letter is relative again.
            None if command == Some('m') => {
                command = Some('l');
                text.push('l');
            }
            None => {}
        }
        let command = command?;
        let [dx, dy] = if first || command.is_ascii_uppercase() { by } else { [0.0; 2] };
        let points = match command.to_ascii_uppercase() {
            'Z' => 0,
            'H' => {
                write(&mut text, reader.number()?, dx);
                0
            }
            'V' => {
                write(&mut text, reader.number()?, dy);
                0
            }
            'A' => {
                for _ in 0..3 {
                    write(&mut text, reader.number()?, 0.0);
                }
                for _ in 0..2 {
                    write(&mut text, f32::from(u8::from(reader.flag()?)), 0.0);
                }
                1
            }
            'C' => 3,
            'S' | 'Q' => 2,
            _ => 1,
        };
        for _ in 0..points {
            write(&mut text, reader.number()?, dx);
            write(&mut text, reader.number()?, dy);
        }
    }
    Some(text)
}

/// Points along the curves, close enough together to stand for them.
pub fn flat(points: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut all = vec![points[0]];
    for (start, piece) in points.iter().step_by(3).zip(points[1..].as_chunks::<3>().0) {
        let [a, b, c, d] = [*start, piece[0], piece[1], piece[2]];
        all.extend((1..=8).map(|i| {
            let (t, u) = (i as f32 / 8.0, 1.0 - i as f32 / 8.0);
            [0, 1].map(|k| u * u * u * a[k] + 3.0 * u * u * t * b[k] + 3.0 * u * t * t * c[k] + t * t * t * d[k])
        }));
    }
    all
}

pub fn line(a: [f32; 2], b: [f32; 2]) -> [[f32; 2]; 3] {
    [towards(a, b, 1.0 / 3.0), towards(a, b, 2.0 / 3.0), b]
}

pub fn towards(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn mirrored(handle: Option<[f32; 2]>, at: [f32; 2]) -> [f32; 2] {
    handle.map_or(at, |[x, y]| [2.0 * at[0] - x, 2.0 * at[1] - y])
}

/// An elliptical arc as cubic curves, after the implementation notes of the SVG specification.
fn arc(from: [f32; 2], radii: [f32; 2], turn: f32, large: bool, sweep: bool, to: [f32; 2]) -> Vec<[[f32; 2]; 3]> {
    if from == to {
        return vec![];
    }
    if radii[0] < 1e-3 || radii[1] < 1e-3 {
        return vec![line(from, to)];
    }
    let (sin, cos) = turn.sin_cos();
    let half = [(from[0] - to[0]) / 2.0, (from[1] - to[1]) / 2.0];
    let [x, y] = [cos * half[0] + sin * half[1], cos * half[1] - sin * half[0]];
    let stretch = ((x / radii[0]).powi(2) + (y / radii[1]).powi(2)).sqrt().max(1.0);
    let [rx, ry] = radii.map(|r| r * stretch);
    let below = (rx * y).powi(2) + (ry * x).powi(2);
    let size = (((rx * ry).powi(2) - below).max(0.0) / below).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let (cx, cy) = (size * rx * y / ry, -size * ry * x / rx);
    let first = ((y - cy) / ry).atan2((x - cx) / rx);
    let last = ((-y - cy) / ry).atan2((-x - cx) / rx);
    let mut angle = last - first;
    if sweep && angle < 0.0 {
        angle += std::f32::consts::TAU;
    } else if !sweep && angle > 0.0 {
        angle -= std::f32::consts::TAU;
    }
    let middle = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    let on = |x: f32, y: f32| {
        let (x, y) = (cx + rx * x, cy + ry * y);
        [middle[0] + cos * x - sin * y, middle[1] + sin * x + cos * y]
    };
    let count = (angle.abs() / std::f32::consts::FRAC_PI_2 - 1e-3).ceil().max(1.0) as usize;
    let step = angle / count as f32;
    let reach = 4.0 / 3.0 * (step / 4.0).tan();
    let mut pieces: Vec<_> = (0..count)
        .map(|i| {
            let ((s1, c1), (s2, c2)) = ((first + step * i as f32).sin_cos(), (first + step * (i + 1) as f32).sin_cos());
            [on(c1 - reach * s1, s1 + reach * c1), on(c2 + reach * s2, s2 - reach * c2), on(c2, s2)]
        })
        .collect();
    if let Some(last) = pieces.last_mut() {
        last[2] = to;
    }
    pieces
}

struct Reader<'a> {
    rest: &'a str,
}

impl Reader<'_> {
    fn skip(&mut self) {
        self.rest = self.rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
    }

    fn command(&mut self) -> Option<char> {
        self.skip();
        let letter = self.rest.chars().next().filter(char::is_ascii_alphabetic)?;
        self.rest = &self.rest[1..];
        // White space at the end must not look like another number.
        self.skip();
        Some(letter)
    }

    fn number(&mut self) -> Option<f32> {
        self.skip();
        let mut end = 0;
        let (mut dot, mut exponent) = (false, false);
        let bytes = self.rest.as_bytes();
        while let Some(&byte) = bytes.get(end) {
            let fits = match byte {
                b'0'..=b'9' => true,
                b'-' | b'+' => end == 0 || matches!(bytes[end - 1], b'e' | b'E'),
                b'.' => !std::mem::replace(&mut dot, true) && !exponent,
                b'e' | b'E' => end > 0 && !std::mem::replace(&mut exponent, true),
                _ => false,
            };
            if !fits {
                break;
            }
            end += 1;
        }
        let number = self.rest[..end].parse::<f32>().ok().filter(|n| n.is_finite())?;
        self.rest = &self.rest[end..];
        self.skip();
        Some(number)
    }

    fn point(&mut self, base: [f32; 2]) -> Option<[f32; 2]> {
        Some([base[0] + self.number()?, base[1] + self.number()?])
    }

    /// The flags of an arc may be written without anything between them.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let flag = self.rest.chars().next().filter(|c| matches!(c, '0' | '1'))?;
        self.rest = &self.rest[1..];
        Some(flag == '1')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ends(data: &str) -> Vec<Vec<[f32; 2]>> {
        let strokes = parse(data).unwrap_or_else(|| panic!("{data} is valid"));
        strokes.iter().map(|s| s.points.iter().step_by(3).copied().collect()).collect()
    }

    #[test]
    fn every_way_to_write_lines_means_the_same() {
        let square = vec![vec![[10.0, 10.0], [30.0, 10.0], [30.0, 30.0], [10.0, 30.0], [10.0, 10.0]]];
        for data in [
            "M10 10 L30 10 L30 30 L10 30 Z",
            "M 10,10 30,10 30,30 10,30 z",
            "m10 10h20v20h-20z",
            "M10 10H30V30H10Z ",
            "M1e1,10 l20-0 0,20-20,.0Z",
        ] {
            assert_eq!(ends(data), square, "{data}");
        }
        assert!(parse("M0 0 L5 5 Z").unwrap()[0].closed);
    }

    #[test]
    fn a_path_can_lift_the_pen() {
        assert_eq!(ends("M0 0 L5 0 M9 9 l1 1"), [[[0.0, 0.0], [5.0, 0.0]], [[9.0, 9.0], [10.0, 10.0]]]);
        // Going on after closing starts again from where the closed part began.
        assert_eq!(ends("M0 0 H5 V5 Z L-3 0")[1], [[0.0, 0.0], [-3.0, 0.0]]);
    }

    #[test]
    fn arcs_stay_on_their_circle() {
        for data in ["M-50 0 A50 50 0 0 1 50 0 A50 50 0 0 1 -50 0", "M0-50a50 50 0 10.01 0z", "M-50 0A50,50 30 1150,0"]
        {
            let strokes = parse(data).unwrap();
            for [x, y] in flat(&strokes[0].points) {
                assert!((x.hypot(y) - 50.0).abs() < 0.2, "{data}: {x} {y}");
            }
        }
    }

    #[test]
    fn smooth_commands_mirror_the_handle_before() {
        let strokes = parse("M0 0 C0 10 10 10 10 0 S20 -10 20 0").unwrap();
        assert_eq!(strokes[0].points[4], [10.0, -10.0]);
        let strokes = parse("M0 0 Q5 9 10 0 T20 0").unwrap();
        let [.., a, _, _] = strokes[0].points[..] else { panic!() };
        assert!((a[0] - 13.333).abs() < 0.01 && (a[1] + 6.0).abs() < 0.01);
    }

    #[test]
    fn moving_a_path_moves_every_point_alike() {
        for data in [
            "M10 10 L30 10 30 30 Z",
            "m10 10 20 0 0 20 z m5 5 h3 v-4",
            "m10 10l20 0 0 20z",
            "M0 0 H20 V9 h-3 C1 2 3 4 5 6 S7 8 9 1 q1 2 3 4 T8 8 A5 5 0 0 1 20 20 a5 5 0 1 0 3 3",
        ] {
            let there = parse(&moved(data, [100.0, -7.5]).unwrap()).unwrap();
            let expected = parse(data).unwrap();
            assert_eq!(there.len(), expected.len());
            for (a, b) in expected.iter().flat_map(|s| &s.points).zip(there.iter().flat_map(|s| &s.points)) {
                assert!((a[0] + 100.0 - b[0]).abs() < 0.1 && (a[1] - 7.5 - b[1]).abs() < 0.1, "{data}: {a:?} {b:?}");
            }
        }
        assert_eq!(moved("M10 10 l5 5 Z", [1.0, 2.0]).unwrap(), "M 11 12l 5 5Z");
        // Many small steps still add up to the same.
        let fine = format!("M0.04 0 h{}", " 0.04".repeat(1000));
        let there = ends(&moved(&fine, [100.0, 0.0]).unwrap())[0].clone();
        assert!((there[0][0] - 100.04).abs() < 0.01 && (there[1000][0] - 140.04).abs() < 0.1);
    }

    #[test]
    fn nonsense_is_refused() {
        for data in ["", "10 10", "L5 5", "M5", "M0 0 L", "M0 0 X5", "M0 0", "M0 0 L1e9 0", "M0 0 Z 5 5", "M0 0 L5 5 ä"]
        {
            assert_eq!(parse(data), None, "{data}");
        }
    }
}
