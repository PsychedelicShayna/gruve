//! Reads the edits of a paint call while the assistant is still writing it, so that things appear one by one.

use serde_json::Value;

/// The arguments of one call, as far as they have been written.
#[derive(Debug, Default)]
pub struct Draft {
    text: String,
    /// How far `text` has been read.
    read: usize,
    /// Open brackets around `read`, outermost first.
    open: Vec<u8>,
    in_string: bool,
    escaped: bool,
    /// Where the edit or the word being read begins.
    start: usize,
    edits: Vec<Value>,
    /// The field of the call that is being read, and whether its name is already followed by its value.
    field: String,
    in_value: bool,
    /// The surface the call names for all its edits.
    surface: Option<String>,
}

/// The nesting in which an edit begins: in the object of arguments, inside a list.
const LIST: &[u8] = b"{[";

impl Draft {
    /// Takes more text. Returns whether there is something new to show.
    pub fn push(&mut self, delta: &str) -> bool {
        self.text.push_str(delta);
        let before = (self.edits.len(), self.surface().is_some());
        // Every character that matters is ASCII, and those bytes never occur inside a longer UTF-8 character.
        for at in self.read..self.text.len() {
            let byte = self.text.as_bytes()[at];
            if self.in_string {
                match byte {
                    _ if self.escaped => self.escaped = false,
                    b'\\' => self.escaped = true,
                    b'"' => {
                        self.in_string = false;
                        if self.open == b"{" {
                            let word = serde_json::from_str(&self.text[self.start..=at]).unwrap_or_default();
                            if !self.in_value {
                                self.field = word;
                            } else if self.field == "surface" {
                                self.surface = Some(word);
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            match byte {
                b'"' => {
                    self.in_string = true;
                    if self.open == b"{" {
                        self.start = at;
                    }
                }
                b'{' | b'[' => {
                    if self.in_edits() && byte == b'{' {
                        self.start = at;
                    }
                    self.open.push(byte);
                }
                b'}' | b']' => {
                    self.open.pop();
                    if byte == b'}' && self.in_edits() {
                        self.edits.extend(serde_json::from_str::<Value>(&self.text[self.start..=at]));
                    }
                }
                b':' | b',' if self.open == b"{" => self.in_value = byte == b':',
                _ => {}
            }
        }
        self.read = self.text.len();
        !self.edits.is_empty() && (self.edits.len(), self.surface().is_some()) != before
    }

    /// Whether the next thing to come is an edit.
    fn in_edits(&self) -> bool {
        self.open == LIST && self.field == "edits"
    }

    /// The edits that are complete.
    pub fn edits(&self) -> &[Value] {
        &self.edits
    }

    /// How many edits show that these are the arguments of the finished call, or nothing if they are another's.
    pub fn grew_into(&self, arguments: &Value) -> Option<usize> {
        let whole = arguments["edits"].as_array()?;
        let same = self.edits.len() <= whole.len()
            && self.edits.iter().zip(whole).all(|(ours, theirs)| alike(ours, theirs))
            && self.surface().is_none_or(|id| arguments["surface"] == id);
        Some(self.edits.len()).filter(|_| same)
    }

    /// The surface the call names for all its edits.
    pub fn surface(&self) -> Option<&str> {
        self.surface.as_deref()
    }
}

/// Whether two values mean the same. On the way through JavaScript, `10.0` becomes `10`.
fn alike(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| alike(a, b)),
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(key, a)| b.get(key).is_some_and(|b| alike(a, b)))
        }
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn edits_come_out_whole_however_the_text_is_cut() {
        let edits = json!([
            {"op": "open", "surface": "a", "title": "Brackets } ] and \"quotes\" \\"},
            {"kind": "group", "of": ["ä", "b"], "deep": {"er": [{"x": 1}]}},
        ]);
        let text = json!({"edits": edits}).to_string();
        for size in 1..12 {
            let mut draft = Draft::default();
            let mut completed = 0;
            let characters: Vec<char> = text.chars().collect();
            for piece in characters.chunks(size) {
                completed += usize::from(draft.push(&piece.iter().collect::<String>()));
            }
            assert_eq!(json!(draft.edits()), edits, "cut into pieces of {size}");
            assert!(completed >= 1);
        }
    }

    #[test]
    fn an_unfinished_edit_is_not_shown() {
        let mut draft = Draft::default();
        assert!(!draft.push(r#"{"edits":[{"kind":"note","text":"hal"#));
        assert!(draft.edits().is_empty());
        assert!(draft.push(r#"f"}"#));
        assert_eq!(draft.edits().len(), 1);
    }

    #[test]
    fn the_surface_is_known_wherever_it_is_written() {
        let mut draft = Draft::default();
        assert!(!draft.push(r#"{"surface":"pl"#));
        assert_eq!(draft.surface(), None);
        assert!(!draft.push(r#"an","edits":["#));
        assert_eq!(draft.surface(), Some("plan"));
        assert!(draft.push(r#"{"op":"set","surface":"other"}"#));
        let mut draft = Draft::default();
        assert!(draft.push(r#"{"edits":[{"op":"open","surface":"other"}]"#));
        assert_eq!(draft.surface(), None);
        assert!(draft.push(r#","surface":"plan"}"#));
        assert_eq!(draft.surface(), Some("plan"));
    }

    #[test]
    fn other_fields_are_not_mistaken_for_the_surface_or_the_edits() {
        let mut draft = Draft::default();
        let text = r#"{"comment":"surface","v":true,"notes":[{"op":"tidy"}],"surface":"s","edits":[{"op":"remove"}]}"#;
        assert!(draft.push(text));
        assert_eq!(draft.surface(), Some("s"));
        assert_eq!(draft.edits(), [json!({"op": "remove"})]);
    }
}
