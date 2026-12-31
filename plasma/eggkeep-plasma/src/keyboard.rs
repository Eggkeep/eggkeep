//! The Rust behind the `Keyboard` QML object, through which Eggkeep's login screen learns whether Caps Lock is on (#973)
//! and which keyboard layout is in use (#974).
//!
//! Qt tells QML neither, and a key press says less, because Caps Lock may be on before the first one. Linux shows the
//! lamps of every keyboard as files that everybody may read, and the compositor sets them. Its Scroll Lock lamp is lit
//! while another layout than the first is in use, because `eggkeep-login-screen`, the script that starts the login
//! screen, asks for that (`grp_led:scroll`). The layouts and options themselves are in the environment, where the same
//! script puts them for the compositor.
//!
//! `look()` reads the lamps once and sets `capsLock` and `layoutsJson`; the screen decides how often. A keyboard without
//! a lamp for Caps Lock is not noticed. Nothing here writes a file or starts a program (ADR-0026).
//!
//! C4 component: `agentLink` ([workspace.dsl](https://github.com/Eggkeep/eggkeep-architecture/blob/main/workspace.dsl))

use core::pin::Pin;
use std::path::Path;

use cxx_qt_lib::QString;

use crate::bridge::qobject::Keyboard;

/// Where Linux shows the lamps: one directory each, named after its device and what it is for, such as
/// `input3::capslock`.
const LAMPS: &str = "/sys/class/leds";

/// How the name of a lamp for Caps Lock ends.
const CAPS_LOCK: &str = "::capslock";

/// How the name of a lamp for Scroll Lock ends.
const SCROLL_LOCK: &str = "::scrolllock";

/// The Rust side of `Keyboard`.
#[derive(Default)]
pub struct KeyboardRust {
    /// Whether the Caps Lock lamp of a keyboard was lit at the last look.
    pub(crate) caps_lock: bool,
    /// The layouts that may be in use, a JSON list of names such as `["DK"]`: one when it is known, several when the
    /// lamps cannot tell, none when the login screen was given none.
    pub(crate) layouts_json: QString,
    /// The options of the keyboard as the compositor got them, such as `grp:alt_shift_toggle,grp_led:scroll`; they say
    /// which keys change the layout.
    pub(crate) options: QString,
}

/// Whether each lamp in the directory `lamps` whose name ends with `kind` is lit. What cannot be read is left out.
fn lit(lamps: &Path, kind: &str) -> Vec<bool> {
    let Ok(lamps) = std::fs::read_dir(lamps) else {
        return Vec::new();
    };
    lamps
        .flatten()
        .filter(|lamp| lamp.file_name().to_string_lossy().ends_with(kind))
        .filter_map(|lamp| std::fs::read_to_string(lamp.path().join("brightness")).ok())
        .filter_map(|brightness| brightness.trim().parse::<u32>().ok())
        .map(|brightness| brightness > 0)
        .collect()
}

/// Whether `options` holds the option `wanted`.
fn has(options: &str, wanted: &str) -> bool {
    options.split(',').any(|option| option == wanted)
}

/// Whether a Caps Lock lamp in the directory `lamps` is lit (`a_lit_lamp_of_any_keyboard_means_caps_lock`). What cannot
/// be read counts as not lit (`without_a_lamp_nothing_is_claimed`), and so does a lamp that `options` uses for the
/// layout (`a_caps_lock_lamp_that_shows_the_layout_does_not_count`).
fn caps_lock(lamps: &Path, options: &str) -> bool {
    !has(options, "grp_led:caps") && lit(lamps, CAPS_LOCK).contains(&true)
}

/// The names of the layouts that may be in use, of those in `layouts` with their `variants`. The Scroll Lock lamp tells
/// the first from the others (`the_lamp_tells_the_first_layout_from_the_others`), but only when `options` gives it that
/// meaning and there is one; otherwise all of them may be (`without_the_lamp_no_layout_is_named`).
fn in_use(lamps: &Path, layouts: &str, variants: &str, options: &str) -> Vec<String> {
    let mut variants = variants.split(',');
    let mut names: Vec<String> = layouts
        .split(',')
        .map(|layout| (layout, variants.next().unwrap_or("")))
        .filter(|(layout, _)| !layout.is_empty())
        .map(|(layout, variant)| match variant {
            "" => layout.to_uppercase(),
            variant => format!("{} ({variant})", layout.to_uppercase()),
        })
        .collect();
    if names.len() < 2 || !has(options, "grp_led:scroll") {
        return names;
    }
    match lit(lamps, SCROLL_LOCK) {
        lamps if lamps.is_empty() => names,
        lamps if lamps.contains(&true) => names.split_off(1),
        _ => names.drain(..1).collect(),
    }
}

/// A setting of the keyboard that the compositor was given, or nothing.
fn given(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

impl Keyboard {
    /// Reads the lamps and sets the properties. The files are the kernel's own and answer at once, so this needs no
    /// thread.
    pub fn look(mut self: Pin<&mut Self>) {
        let options = given("XKB_DEFAULT_OPTIONS");
        let layouts = given("XKB_DEFAULT_LAYOUT");
        let variants = given("XKB_DEFAULT_VARIANT");
        let lamps = Path::new(LAMPS);
        let names = in_use(lamps, &layouts, &variants, &options);
        let json = serde_json::to_string(&names).unwrap_or_default();
        self.as_mut().set_caps_lock(caps_lock(lamps, &options));
        self.as_mut().set_layouts_json(QString::from(&json));
        self.set_options(QString::from(&options));
    }
}

#[cfg(test)]
mod tests;
