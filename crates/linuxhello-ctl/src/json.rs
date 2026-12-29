//! What the commands with `--json` share: the number of the format, the flag and the escape of a
//! string. The objects are small and flat, so they are written by hand and need no library.
//!
//! C4 component: `cliCommands` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

/// The number of the JSON format, the first field of every object. A change that breaks a reader
/// raises it.
pub const FORMAT: u32 = 1;

/// Takes one `--json` out of `words` and says whether there was one. A second one stays and is then
/// a word the command does not know.
pub fn asked_for(words: &mut Vec<&str>) -> bool {
    match words.iter().position(|word| *word == "--json") {
        Some(at) => {
            words.remove(at);
            true
        }
        None => false,
    }
}

/// `text` as a JSON string: the quote, the backslash and every character that could act on a
/// terminal ([`crate::policy::printable`]) are escaped, and newline and tab too
/// (`json_escapes_what_a_reason_can_hold`).
pub fn string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
            out.push(c);
        } else if !c.is_control()
            && crate::policy::printable(c.encode_utf8(&mut [0; 4]))
                .chars()
                .eq([c])
        {
            out.push(c);
        } else {
            // Every such character is below U+10000, so one escape holds it.
            out.push_str(&format!("\\u{:04x}", u32::from(c)));
        }
    }
    out.push('"');
    out
}

/// `text` as a JSON string, or `null`.
pub fn string_or_null(text: Option<&str>) -> String {
    text.map_or("null".to_string(), string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_escapes_what_a_reason_can_hold() {
        assert_eq!(string("plain é ✓ 🙂"), "\"plain é ✓ 🙂\"");
        assert_eq!(string("a\"b\\c"), r#""a\"b\\c""#);
        assert_eq!(
            string("\n\t\u{1b}\u{7f}\u{9b}\u{202e}"),
            r#""\u000a\u0009\u001b\u007f\u009b\u202e""#
        );
        assert_eq!(string_or_null(None), "null");
    }
}
