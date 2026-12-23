//! Text that others wrote: titles, class names, key names.

const LONGEST: usize = 120;

/// One short line. Such text can end up in a prompt or in a question to the person, where it
/// must not pass for a line of its own, or look different from what it says.
pub(crate) fn make_one_short_line(text: &str) -> String {
    let visible: String = text
        .chars()
        .filter(|character| !is_invisible(*character))
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    let line = visible.split_whitespace().collect::<Vec<_>>().join(" ");

    if line.chars().count() <= LONGEST {
        return line;
    }
    line.chars().take(LONGEST - 1).chain(['…']).collect()
}

/// Characters without a shape. Some turn the reading direction around, others hide a message.
fn is_invisible(character: char) -> bool {
    matches!(
        character,
        '\u{ad}'
            | '\u{61c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{e0000}'..='\u{e007f}'
    )
}
