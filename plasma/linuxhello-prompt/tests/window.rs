//! The tests of the prompt's window, which is QML: `tests/tst_prompt.qml`, run without a screen by
//! Qt's `qmltestrunner`. Started from here so that `cargo test -- --include-ignored`, which CI runs,
//! covers them. A stand-in for the Agent Link plugin takes the place of the real one.

// The crate's build script links cxx-qt-lib's start-up code into this test too, which needs the
// library.
use cxx_qt_lib as _;
use std::path::Path;
use std::process::Command;

/// The stand-in for the plugin's `PasskeyRequest`: it records its calls, and a request waits.
const REQUEST: &str = r#"import QtQuick
QtObject {
    property string website: ""
    property string phase: ""
    property bool fingerprint: false
    property bool fingerprintStarting: false
    property bool pin: false
    property string accountsJson: ""
    property int chosen: -1
    property bool secondPasskey: false
    property bool newPasskey: false
    property bool pinPaused: false
    property string pinReason: ""
    property bool pinWrong: false
    property string coloursJson: ""
    property var calls: []
    function load() { calls.push("load"); website = "stand-in.example"; phase = "waiting"; }
    function choose(number) { calls.push("choose " + number); }
    function askMethods() { calls.push("askMethods"); }
    function refuse() { calls.push("refuse"); phase = "sending"; }
    function sendPin(pin) { calls.push("pin"); phase = "sending"; }
}
"#;

#[test]
#[ignore = "needs Qt 6's qmltestrunner; run with `cargo test -- --ignored`"]
fn the_window_says_and_does_what_the_request_allows() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let imports = Path::new(env!("CARGO_TARGET_TMPDIR")).join("prompt-qml");
    let module = imports.join("io/github/LinuxHello/AgentLink");
    std::fs::create_dir_all(&module).unwrap();
    std::fs::write(module.join("PasskeyRequest.qml"), REQUEST).unwrap();
    std::fs::write(
        module.join("qmldir"),
        "module io.github.LinuxHello.AgentLink\nPasskeyRequest 1.0 PasskeyRequest.qml\n",
    )
    .unwrap();
    let runner = ["/usr/lib/qt6/bin/qmltestrunner", "/usr/bin/qmltestrunner6"]
        .into_iter()
        .find(|path| Path::new(path).exists())
        .expect("Qt 6's qmltestrunner (Ubuntu: qt6-declarative-dev-tools)");
    let ran = Command::new(runner)
        .env("QT_QPA_PLATFORM", "offscreen")
        .arg("-import")
        .arg(&imports)
        .arg("-input")
        .arg(here.join("tests/tst_prompt.qml"))
        .output()
        .expect("qmltestrunner starts");
    let said = String::from_utf8_lossy(&ran.stdout) + String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}");
    // Without a screen Qt cannot pass a window's smallest size on, and says so; nothing else.
    let warned = said
        .lines()
        .any(|line| line.contains("QWARN") && !line.contains("propagateSizeHints()"));
    assert!(!warned, "{said}");
    assert!(said.contains(" 0 failed, 0 skipped"), "{said}");
}

/// The rule of ADR-0026: the window starts no program and opens nothing.
#[test]
fn the_window_starts_no_program() {
    let qml = Path::new(env!("CARGO_MANIFEST_DIR")).join("qml");
    let mut files = 0;
    for file in std::fs::read_dir(qml).unwrap() {
        let path = file.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        files += 1;
        for word in [
            "Process",
            "openUrlExternally",
            "XMLHttpRequest",
            "createQmlObject",
            "LocalStorage",
            "http:",
            "https:",
        ] {
            assert!(!text.contains(word), "{} names {word}", path.display());
        }
    }
    assert!(files >= 2, "the window's files were not found");
}

/// The script that writes the desktop's colours for the window (ADR-0034, amendment of 2026-12-28).
#[test]
fn the_script_writes_eight_colours_and_nothing_else() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../colours/test-colours.sh");
    let ran = Command::new("bash").arg(script).output().unwrap();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stdout)
    );
}

/// The passkey window and the setup wizard follow the desktop in the same way.
#[test]
fn both_windows_have_the_same_colours() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |path| std::fs::read_to_string(here.join(path)).unwrap();
    assert_eq!(
        read("qml/Colours.qml"),
        read("../linuxhello-setup/qml/Colours.qml")
    );
}

/// The window cannot open the page of questions and answers, so it names it. The address is the one the links
/// of the other windows open, which `scripts/check-website-answers.sh` compares with the published page.
#[test]
fn the_window_names_the_same_page_as_the_links() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let links = std::fs::read_to_string(here.join("../linuxhello-plasma/src/answers.rs")).unwrap();
    let page = links
        .lines()
        .find_map(|line| line.strip_prefix("const PAGE: &str = \"https://"))
        .and_then(|rest| rest.strip_suffix("\";"))
        .expect("the page's address in answers.rs");
    assert!(links.contains("\n    \"pin-paused\",\n"));
    let window = std::fs::read_to_string(here.join("qml/Prompt.qml")).unwrap();
    let named = format!("\"More information: {page}\"");
    assert_eq!(window.matches(&named).count(), 1, "{named}");
    assert_eq!(window.matches("\"#pin-paused\"").count(), 1);
}
