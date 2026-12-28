//! The colours of the person's desktop, for the passkey window (ADR-0034, amendment of 2026-12-28).
//!
//! In plain words: the window may not read the home directory, where Plasma keeps the colours. A script in the
//! person's session writes eight of them to a file in the runtime directory. Every program of the person can
//! write that file, so nothing in it is trusted: exactly eight lines with a known name and a colour, and only
//! colours a person can read. Anything else counts as no file, and the window keeps its own colours
//! (`only_eight_colours_that_can_be_read_are_taken`, `a_file_that_is_not_plain_is_not_read`).

use std::io::Read;
use std::path::Path;

use rustix::fs::{open, Mode, OFlags};

/// The file's name in the person's runtime directory.
const FILE: &str = "linuxhello-colours";

/// The names of the colours, as Qt's `SystemPalette` calls them.
const NAMES: [&str; 8] = [
    "window",
    "windowText",
    "base",
    "text",
    "button",
    "buttonText",
    "highlight",
    "highlightedText",
];

/// Each background with the text on it. The selection is not among them: many schemes have white on a light
/// blue there, and the window picks black or white itself then.
const PAIRS: [(&str, &str); 3] = [
    ("window", "windowText"),
    ("base", "text"),
    ("button", "buttonText"),
];

/// The most bytes the file may have.
const MOST: usize = 1024;

/// The smallest contrast between a text and its background, as WCAG 2 asks for text.
const CONTRAST: f64 = 4.5;

/// The colours in the person's runtime directory as a JSON object for QML; empty text without usable ones.
pub(crate) fn desktop() -> String {
    std::env::var_os("XDG_RUNTIME_DIR")
        .and_then(|dir| read(&Path::new(&dir).join(FILE)))
        .and_then(|text| accept(&text))
        .unwrap_or_default()
}

/// The text of the file at `path`: an ordinary file of at most [`MOST`] bytes that is no link. A pipe does not
/// make the window wait.
fn read(path: &Path) -> Option<String> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = std::fs::File::from(open(path, flags, Mode::empty()).ok()?);
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    let most = u64::try_from(MOST).ok()? + 1;
    file.take(most).read_to_string(&mut text).ok()?;
    (text.len() <= MOST).then_some(text)
}

/// The colours in `text` as a JSON object, when it holds each of [`NAMES`] once, nothing else, and every text
/// can be read on its background.
fn accept(text: &str) -> Option<String> {
    let mut colours = serde_json::Map::new();
    let mut parts = std::collections::BTreeMap::new();
    for line in text.lines() {
        let (name, colour) = line.split_once('=')?;
        let name = NAMES.into_iter().find(|known| *known == name)?;
        if parts.insert(name, channels(colour)?).is_some() {
            return None;
        }
        colours.insert(name.to_string(), colour.into());
    }
    let readable = |(back, front): (&str, &str)| {
        contrast(*parts.get(back)?, *parts.get(front)?)
            .ge(&CONTRAST)
            .then_some(())
    };
    if parts.len() != NAMES.len() || !PAIRS.into_iter().all(|pair| readable(pair).is_some()) {
        return None;
    }
    Some(serde_json::Value::Object(colours).to_string())
}

/// Red, green and blue of a colour written as `#eff0f1`.
fn channels(colour: &str) -> Option<[u8; 3]> {
    let digits = colour.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let part = |at: usize| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

/// How much two colours differ, from 1 to 21, as WCAG 2 defines it.
fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let light = |colour: [u8; 3]| {
        let [r, g, b] = colour.map(|part| {
            let part = f64::from(part) / 255.0;
            if part <= 0.04045 {
                part / 12.92
            } else {
                ((part + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::{accept, read, MOST};

    const BREEZE: &str = "window=#eff0f1\nwindowText=#232629\nbase=#ffffff\ntext=#232629\nbutton=#fcfcfc\nbuttonText=#232629\nhighlight=#3daee9\nhighlightedText=#ffffff\n";

    #[test]
    fn only_eight_colours_that_can_be_read_are_taken() {
        let taken: serde_json::Value = serde_json::from_str(&accept(BREEZE).unwrap()).unwrap();
        assert_eq!(taken["window"], "#eff0f1");
        assert_eq!(taken.as_object().unwrap().len(), 8);
        for (from, to) in [
            ("window=#eff0f1\n", ""),
            ("window=#eff0f1\n", "window=#eff0f1\nwindow=#eff0f1\n"),
            ("window=#eff0f1\n", "window=#eff0f1\nwebsite=#ffffff\n"),
            ("window=#eff0f1\n", "window=#eff0f1\n\n"),
            ("#eff0f1", "white"),
            ("#eff0f1", "#eff0f"),
            ("#eff0f1", "#eff0f1ff"),
            ("#eff0f1", "#+ff0f1"),
            ("#eff0f1", "#é0f1"),
            ("#eff0f1", "url(file:///etc/passwd)"),
            // A text that cannot be seen: the website's name would be hidden.
            ("windowText=#232629", "windowText=#eff0f1"),
            ("\ntext=#232629", "\ntext=#ffffff"),
            ("buttonText=#232629", "buttonText=#e0e0e0"),
        ] {
            let changed = BREEZE.replacen(from, to, 1);
            assert_ne!(changed, BREEZE);
            assert_eq!(accept(&changed), None, "{to}");
        }
        assert_eq!(accept(""), None);
    }

    #[test]
    fn a_file_that_is_not_plain_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("colours");
        std::fs::write(&file, BREEZE).unwrap();
        assert_eq!(read(&file).as_deref(), Some(BREEZE));
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert_eq!(read(&link), None);
        assert_eq!(read(dir.path()), None);
        assert_eq!(read(&dir.path().join("none")), None);
        // A pipe nobody writes to must not hold the window up.
        let pipe = dir.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        assert_eq!(read(&pipe), None);
        std::fs::write(&file, "x".repeat(MOST + 1)).unwrap();
        assert_eq!(read(&file), None);
    }
}
