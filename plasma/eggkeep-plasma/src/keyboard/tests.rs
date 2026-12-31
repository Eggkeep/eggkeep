use super::*;
use std::fs;
use tempfile::TempDir;

/// A directory like `/sys/class/leds` with these lamps and what their file `brightness` holds.
fn lamps(lamps: &[(&str, &str)]) -> TempDir {
    let dir = TempDir::new().unwrap();
    for (name, brightness) in lamps {
        fs::create_dir(dir.path().join(name)).unwrap();
        fs::write(dir.path().join(name).join("brightness"), brightness).unwrap();
    }
    dir
}

#[test]
fn a_lit_lamp_of_any_keyboard_means_caps_lock() {
    let on = |all: &[(&str, &str)]| caps_lock(lamps(all).path(), "");
    assert!(on(&[("input1::capslock", "1\n")]));
    assert!(on(&[("input1::capslock", "255\n")]));
    assert!(on(&[
        ("input1::capslock", "0\n"),
        ("input22::capslock", "1\n")
    ]));
    assert!(!on(&[
        ("input1::capslock", "0\n"),
        ("input22::capslock", "0\n")
    ]));
}

#[test]
fn other_lamps_do_not_count() {
    let dir = lamps(&[
        ("input1::capslock", "0\n"),
        ("input1::numlock", "1\n"),
        ("input1::scrolllock", "1\n"),
        ("platform::micmute", "1\n"),
    ]);
    assert!(!caps_lock(dir.path(), ""));
}

#[test]
fn without_a_lamp_nothing_is_claimed() {
    let dir = lamps(&[("input1::numlock", "1\n"), ("input2::capslock", "bright\n")]);
    fs::create_dir(dir.path().join("input3::capslock")).unwrap();
    assert!(!caps_lock(dir.path(), ""));
    assert!(!caps_lock(&dir.path().join("missing"), ""));
}

#[test]
fn a_caps_lock_lamp_that_shows_the_layout_does_not_count() {
    let dir = lamps(&[("input1::capslock", "1\n")]);
    assert!(!caps_lock(dir.path(), "grp:caps_toggle,grp_led:caps"));
}

/// The layouts that may be in use, with `layouts`, `variants` and `options` as cage gets them.
fn named(dir: &TempDir, layouts: &str, variants: &str, options: &str) -> Vec<String> {
    in_use(dir.path(), layouts, variants, options)
}

#[test]
fn one_layout_needs_no_lamp() {
    let dir = lamps(&[]);
    assert_eq!(named(&dir, "dk", "", ""), ["DK"]);
    assert_eq!(named(&dir, "us", "intl", ""), ["US (intl)"]);
    assert_eq!(named(&dir, "", "", ""), [""; 0]);
}

#[test]
fn the_lamp_tells_the_first_layout_from_the_others() {
    let led = "grp:alt_shift_toggle,grp_led:scroll";
    let off = lamps(&[("input1::scrolllock", "0\n"), ("input1::capslock", "1\n")]);
    let on = lamps(&[("input1::scrolllock", "1\n")]);
    assert_eq!(named(&off, "us,dk", "", led), ["US"]);
    assert_eq!(named(&on, "us,dk", "", led), ["DK"]);
    assert_eq!(named(&on, "us,us", ",intl", led), ["US (intl)"]);
    assert_eq!(named(&on, "us,dk,de", "", led), ["DK", "DE"]);
}

#[test]
fn without_the_lamp_no_layout_is_named() {
    let led = "grp_led:scroll";
    let none = lamps(&[("input1::capslock", "1\n")]);
    assert_eq!(named(&none, "us,dk", "", led), ["US", "DK"]);
    let other_use = lamps(&[("input1::scrolllock", "1\n")]);
    assert_eq!(named(&other_use, "us,dk", "", "grp_led:num"), ["US", "DK"]);
}
