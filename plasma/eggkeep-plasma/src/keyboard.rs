//! The Rust behind the `Keyboard` QML object, through which Eggkeep's login screen learns whether Caps Lock is on (#973).
//!
//! QML has no property for it, and a key press says less, because Caps Lock may be on before the first one. Linux shows
//! the lamps of every keyboard as files that everybody may read, and the compositor sets the lamp when the key is
//! pressed. `look()` reads them once and sets `capsLock`; the screen decides how often. A keyboard without such a lamp
//! is not noticed. Nothing here writes a file or starts a program (ADR-0026).
//!
//! C4 component: `agentLink` ([workspace.dsl](https://github.com/Eggkeep/eggkeep-architecture/blob/main/workspace.dsl))

use core::pin::Pin;
use std::path::Path;

use crate::bridge::qobject::Keyboard;

/// Where Linux shows the lamps: one directory each, named after its device and what it is for, such as
/// `input3::capslock`.
const LAMPS: &str = "/sys/class/leds";

/// How the name of a lamp for Caps Lock ends.
const CAPS_LOCK: &str = "::capslock";

/// The Rust side of `Keyboard`.
#[derive(Default)]
pub struct KeyboardRust {
    /// Whether the Caps Lock lamp of a keyboard was lit at the last look.
    pub(crate) caps_lock: bool,
}

/// Whether a Caps Lock lamp in the directory `lamps` is lit (`a_lit_lamp_of_any_keyboard_means_caps_lock`). What cannot
/// be read counts as not lit (`without_a_lamp_nothing_is_claimed`).
fn caps_lock(lamps: &Path) -> bool {
    let Ok(lamps) = std::fs::read_dir(lamps) else {
        return false;
    };
    lamps
        .flatten()
        .filter(|lamp| lamp.file_name().to_string_lossy().ends_with(CAPS_LOCK))
        .filter_map(|lamp| std::fs::read_to_string(lamp.path().join("brightness")).ok())
        .any(|brightness| brightness.trim().parse::<u32>().is_ok_and(|b| b > 0))
}

impl Keyboard {
    /// Reads the lamps and sets `capsLock`. The files are the kernel's own and answer at once, so this needs no thread.
    pub fn look(self: Pin<&mut Self>) {
        self.set_caps_lock(caps_lock(Path::new(LAMPS)));
    }
}

#[cfg(test)]
mod tests;
