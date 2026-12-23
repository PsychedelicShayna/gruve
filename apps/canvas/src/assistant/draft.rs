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
    /// Where the edit being read begins.
    start: usize,
    edits: Vec<Value>,
}

/// The nesting in which an edit begins: in the object of arguments, inside a list.
const LIST: &[u8] = b"{[";

impl Draft {
    /// Takes more text. Returns whether it completed at least one edit.
    pub fn push(&mut self, delta: &str) -> bool {
        self.text.push_str(delta);
        let before = self.edits.len();
        // Every character that matters is ASCII, and those bytes never occur inside a longer UTF-8 character.
        for at in self.read..self.text.len() {
            let byte = self.text.as_bytes()[at];
            if self.in_string {
                match byte {
                    _ if self.escaped => self.escaped = false,
                    b'\\' => self.escaped = true,
                    b'"' => self.in_string = false,
                    _ => {}
                }
                continue;
            }
            match byte {
                b'"' => self.in_string = true,
                b'{' | b'[' => {
                    if self.open == LIST && byte == b'{' {
                        self.start = at;
                    }
                    self.open.push(byte);
                }
                b'}' | b']' => {
                    self.open.pop();
                    if byte == b'}' && self.open == LIST {
                        self.edits.extend(serde_json::from_str::<Value>(&self.text[self.start..=at]));
                    }
                }
                _ => {}
            }
        }
        self.read = self.text.len();
        self.edits.len() > before
    }

    /// The edits that are complete.
    pub fn edits(&self) -> &[Value] {
        &self.edits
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
}
