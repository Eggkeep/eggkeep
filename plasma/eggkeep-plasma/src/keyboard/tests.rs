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
    let on = |all: &[(&str, &str)]| caps_lock(lamps(all).path());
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
    assert!(!caps_lock(dir.path()));
}

#[test]
fn without_a_lamp_nothing_is_claimed() {
    let dir = lamps(&[("input1::numlock", "1\n"), ("input2::capslock", "bright\n")]);
    fs::create_dir(dir.path().join("input3::capslock")).unwrap();
    assert!(!caps_lock(dir.path()));
    assert!(!caps_lock(&dir.path().join("missing")));
}
