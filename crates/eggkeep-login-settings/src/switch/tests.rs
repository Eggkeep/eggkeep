use super::*;
use std::os::unix::fs::symlink;

#[test]
fn both_places_must_say_so() {
    let dir = tempfile::TempDir::new().unwrap();
    let files = Files {
        display_manager: dir.path().join("dm"),
        greetd: dir.path().join("greetd"),
    };
    let set = |unit: &str, config: &str| {
        let _ = std::fs::remove_file(&files.display_manager);
        symlink(
            format!("/usr/lib/systemd/system/{unit}"),
            &files.display_manager,
        )
        .unwrap();
        std::fs::write(&files.greetd, config).unwrap();
        files.is_on()
    };
    let changed = "[default_session]\n# eggkeep, was: command = \"agreety\"\ncommand = \"x\"\n";
    assert!(!files.is_on(), "a computer without a login screen");
    assert!(set("greetd.service", changed));
    assert!(!set("sddm.service", changed), "SDDM shows it");
    assert!(
        !set("greetd.service", "command = \"agreety\"\n"),
        "greetd shows its own"
    );
}
