//! Tests of what `notify` shows, with a scripted Agent and a notifier that records.

use std::cell::Cell;
use std::path::Path;

use super::*;

/// A machine whose Agent answers `reply`.
struct Scripted(Option<Vec<Reported>>, Cell<u32>);

impl Scripted {
    /// One whose Agent answers `reply` and was told nothing yet.
    fn new(reply: Option<Vec<Reported>>) -> Self {
        Self(reply, Cell::new(0))
    }
}

impl Host for Scripted {
    fn agent_status(&self) -> Option<Vec<Reported>> {
        self.0.clone()
    }
    fn unit_active(&self, _unit: &str) -> Option<bool> {
        panic!("notify asks no unit")
    }
    fn fingerprint_reader(&self) -> Option<bool> {
        panic!("notify asks no reader")
    }
    fn read(&self, path: &Path) -> Option<String> {
        assert_eq!(
            path.to_str(),
            Some(SETTINGS_PAGES),
            "notify reads no other file"
        );
        Some(String::new())
    }
    fn now(&self) -> u64 {
        10_000
    }
    fn wrong_pins_told(&self) {
        self.1.set(self.1.get() + 1);
    }
}

/// Records what it was asked to show; refuses everything when `refuse`.
#[derive(Default)]
struct Shown {
    notes: Vec<Note>,
    refuse: bool,
}

impl Notifier for Shown {
    fn show(&mut self, note: &Note) -> bool {
        self.notes.push(note.clone());
        !self.refuse
    }
}

fn reported(code: &str, severity: &str, sentence: &str) -> Reported {
    Reported {
        code: code.into(),
        severity: severity.into(),
        sentence: sentence.into(),
    }
}

#[test]
fn a_pin_that_expires_soon_gives_one_notification() {
    let host = Scripted::new(Some(vec![reported(
        "pin-expires-soon: 5",
        "warning",
        "Your PIN expires in 5 days. Change it with linuxhello-ctl pin change.",
    )]));
    let mut shown = Shown::default();
    assert_eq!(run(&host, &mut shown), 0);
    assert_eq!(shown.notes.len(), 1);
    // The days come from the code; the Agent's sentence, which names a command, is not shown.
    assert!(
        shown.notes[0].body.contains("in 5 days"),
        "{:?}",
        shown.notes
    );
    assert!(!shown.notes[0].body.contains("linuxhello-ctl"));
    assert!(!shown.notes[0].urgent);

    let tomorrow = notes_for(&[reported("pin-expires-soon: 1", "warning", "x")], true);
    assert!(tomorrow[0].body.contains("tomorrow"), "{tomorrow:?}");
}

#[test]
fn only_what_to_act_on_is_notified() {
    let conditions = vec![
        reported(
            "tpm-dictionary-limit-low",
            "warning",
            "a note for the administrator",
        ),
        reported("pin-locked", "warning", "locked"),
        reported("pin-expired", "warning", "expired"),
        reported("tpm-cleared", "severe", "The TPM no longer holds the key."),
        reported("something-new", "severe", "A sentence of a newer Agent."),
        reported("pin-expires-soon", "warning", "a code without its days"),
    ];
    let notes = notes_for(&conditions, true);
    let bodies: Vec<&str> = notes.iter().map(|n| n.body.as_str()).collect();
    // Severe first, then the expiry; at most three; warnings for the administrator, the lock and
    // a code whose days cannot be read are not notified.
    assert_eq!(notes.len(), 3, "{notes:?}");
    assert_eq!(
        bodies[..2],
        [
            "The TPM no longer holds the key.",
            "A sentence of a newer Agent."
        ]
    );
    assert!(notes[0].urgent && notes[1].urgent && !notes[2].urgent);
    assert!(bodies[2].contains("has expired"));
}

#[test]
fn a_paused_pin_gives_one_notification_after_the_sign_in() {
    let notes = notes_for(
        &[reported(
            "pin-paused: 45",
            "warning",
            "The Agent's own sentence.",
        )],
        true,
    );
    assert_eq!(notes.len(), 1, "{notes:?}");
    let Note {
        summary,
        body,
        urgent,
        ..
    } = &notes[0];
    assert_eq!(summary, "Too many wrong PINs on this computer");
    assert!(body.contains("at most 45 minutes"), "{body}");
    assert!(body.contains("may have tried"), "{body}");
    assert!(!body.contains("The Agent's own sentence."), "{body}");
    assert!(!urgent);

    let one = notes_for(&[reported("pin-paused: 1", "warning", "x")], true);
    assert!(one[0].body.contains("at most 1 minute."), "{one:?}");
}

#[test]
fn a_paused_pin_names_the_way_out_where_there_is_one() {
    use linuxhello_dbus::status::{pin_paused_code, pin_paused_sentence};
    let body = |password_ends_it, pages| {
        let paused = reported(
            &pin_paused_code(14 * 3600),
            "warning",
            &pin_paused_sentence(14 * 3600, password_ends_it),
        );
        notes_for(&[paused], pages).remove(0).body
    };
    let said = body(true, true);
    assert_eq!(
        said,
        "Your PIN is paused to protect the computer's security chip. You can use it again in at most 14 hours. To use it now, open Linux Hello in the system settings, choose PIN and press \"Unlock the PIN now\". It asks for your account password. Was that not you? Then somebody may have tried your PIN."
    );
    // Whoever has ended this pause once already cannot do it again, and without the pages there is no button.
    for (password_ends_it, pages) in [(false, true), (true, false), (false, false)] {
        let said = body(password_ends_it, pages);
        assert!(!said.contains("To use it now"), "{said}");
        assert!(said.contains("at most 14 hours. Was that"), "{said}");
    }
}

#[test]
fn the_way_out_names_the_button_and_the_page_as_they_are_called() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../plasma/kcm/");
    let read = |file: &str| std::fs::read_to_string(format!("{root}{file}")).unwrap();
    assert!(read("ui/LockSection.qml").contains("\"Unlock the PIN now\""));
    assert!(read("settings-linuxhello.desktop").contains("\nName=Linux Hello\n"));
    assert!(read("kcm_linuxhello_pin.json").contains("\"Name\": \"PIN\""));
}

#[test]
fn a_long_pause_is_said_in_hours() {
    for (minutes, said) in [
        (119, "at most 119 minutes."),
        (120, "at most 2 hours."),
        (121, "at most 3 hours."),
        (1920, "at most 32 hours."),
    ] {
        let notes = notes_for(
            &[reported(&format!("pin-paused: {minutes}"), "warning", "x")],
            true,
        );
        assert!(notes[0].body.contains(said), "{minutes}: {notes:?}");
    }
}

#[test]
fn few_tries_left_before_the_pause_are_notified_with_their_number() {
    let notes = notes_for(&[reported("pin-pause-near: 3", "warning", "x")], true);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].summary, "Many wrong PINs on this computer");
    assert!(notes[0].body.contains("After 3 more"), "{notes:?}");
    assert!(notes[0].body.contains("may have tried"), "{notes:?}");
    assert!(!notes[0].urgent);
}

#[test]
fn a_pause_code_without_its_number_is_not_notified() {
    for code in ["pin-paused", "pin-paused: soon", "pin-pause-near"] {
        let notes = notes_for(&[reported(code, "warning", "x")], true);
        assert!(notes.is_empty(), "{code}: {notes:?}");
    }
}

#[test]
fn nothing_is_shown_without_an_answer_or_without_conditions() {
    let mut shown = Shown::default();
    assert_eq!(run(&Scripted::new(None), &mut shown), 1);
    assert_eq!(run(&Scripted::new(Some(vec![])), &mut shown), 0);
    assert!(shown.notes.is_empty());
}

#[test]
fn a_notification_the_service_refuses_is_a_failure() {
    let host = Scripted::new(Some(vec![reported("pin-expired", "warning", "x")]));
    let mut shown = Shown {
        refuse: true,
        ..Shown::default()
    };
    assert_eq!(run(&host, &mut shown), 1);
}

/// What `told` shows at an unlock at which the Agent reports `codes`; `refuse` as in [`Shown`].
fn at_an_unlock(told: &mut Told, codes: &[&str], refuse: bool) -> Vec<String> {
    let host = Scripted::new(Some(
        codes.iter().map(|c| reported(c, "warning", "x")).collect(),
    ));
    let mut shown = Shown {
        refuse,
        ..Shown::default()
    };
    told.after_an_unlock(&host, &mut shown);
    shown.notes.into_iter().map(|n| n.summary).collect()
}

const MANY: &str = "Many wrong PINs on this computer";
const TOO_MANY: &str = "Too many wrong PINs on this computer";

#[test]
fn an_unlock_says_once_that_the_pin_is_paused() {
    let mut told = Told::default();
    assert_eq!(
        at_an_unlock(&mut told, &["pin-paused: 45"], false),
        [TOO_MANY]
    );
    assert!(at_an_unlock(&mut told, &["pin-paused: 30"], false).is_empty());
    // Back to normal in between: the next pause is news.
    assert!(at_an_unlock(&mut told, &[], false).is_empty());
    assert_eq!(
        at_an_unlock(&mut told, &["pin-paused: 45"], false),
        [TOO_MANY]
    );
}

#[test]
fn a_pause_that_follows_a_warning_is_said_too() {
    let mut told = Told::default();
    assert_eq!(
        at_an_unlock(&mut told, &["pin-pause-near: 2"], false),
        [MANY]
    );
    assert!(at_an_unlock(&mut told, &["pin-pause-near: 1"], false).is_empty());
    assert_eq!(
        at_an_unlock(&mut told, &["pin-paused: 45"], false),
        [TOO_MANY]
    );
}

#[test]
fn a_falling_count_is_not_said_again() {
    let mut told = Told::default();
    at_an_unlock(&mut told, &["pin-paused: 45"], false);
    assert!(at_an_unlock(&mut told, &["pin-pause-near: 1"], false).is_empty());
}

#[test]
fn an_unlock_says_nothing_about_an_expiring_pin() {
    let mut told = Told::default();
    let codes = ["pin-expires-soon: 5", "pin-expired", "tpm-cleared"];
    assert!(at_an_unlock(&mut told, &codes, false).is_empty());
    let codes = ["pin-expired", "pin-paused: 45"];
    assert_eq!(at_an_unlock(&mut told, &codes, false), [TOO_MANY]);
}

#[test]
fn a_warning_the_desktop_did_not_take_is_said_at_the_next_unlock() {
    let mut told = Told::default();
    at_an_unlock(&mut told, &["pin-paused: 45"], true);
    // An Agent that does not answer changes nothing either.
    told.after_an_unlock(&Scripted::new(None), &mut Shown::default());
    assert_eq!(
        at_an_unlock(&mut told, &["pin-paused: 44"], false),
        [TOO_MANY]
    );
}

/// The `(app, summary, body, urgency)` of each `Notify` the fake received.
type Received = std::sync::Arc<std::sync::Mutex<Vec<(String, String, String, u8)>>>;

/// A fake notification service that records each `Notify`.
struct FakeService(Received, &'static [&'static str]);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl FakeService {
    async fn get_capabilities(&self) -> Vec<&'static str> {
        self.1.to_vec()
    }
    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        app: String,
        _replaces: u32,
        _icon: String,
        summary: String,
        body: String,
        _actions: Vec<String>,
        hints: HashMap<String, zbus::OwnedVariant>,
        _timeout: i32,
    ) -> u32 {
        let urgency = hints
            .get("urgency")
            .and_then(|v| u8::try_from(v.clone()).ok())
            .unwrap_or(9);
        self.0.lock().unwrap().push((app, summary, body, urgency));
        1
    }
}

/// Starts a message bus of its own for one test; returns it with its address.
fn test_bus() -> (std::process::Child, String) {
    use std::io::{BufRead, BufReader};
    let mut daemon = std::process::Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("dbus-daemon must be installed");
    let mut address = String::new();
    BufReader::new(daemon.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    (daemon, address.trim().to_string())
}

/// What the notification service of a desktop with `capabilities` receives for `note`.
fn received(note: &Note, capabilities: &'static [&'static str]) -> (String, String, String, u8) {
    let (mut daemon, address) = test_bus();
    let seen: Received = std::sync::Arc::default();
    let _service = futures_lite::future::block_on(
        zbus::connection::Builder::address(address.as_str())
            .name("org.freedesktop.Notifications")
            .serve_at(
                "/org/freedesktop/Notifications",
                FakeService(std::sync::Arc::clone(&seen), capabilities),
            )
            .build(),
    )
    .expect("serve the fake service");
    assert!(SessionNotifier::on_bus(address).show(note));
    let _ = daemon.kill();
    let _ = daemon.wait();
    let mut seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "{seen:?}");
    seen.remove(0)
}

#[test]
fn the_session_notifier_calls_the_desktops_notification_service() {
    let note = Note {
        summary: "Linux Hello needs attention".into(),
        body: "The TPM no longer holds the key.".into(),
        urgent: true,
        answer: None,
    };
    assert_eq!(
        received(&note, &["body", SHOWS_LINKS]),
        (
            "Linux Hello".to_string(),
            note.summary.clone(),
            note.body.clone(),
            2
        )
    );
}

#[test]
fn a_notification_about_wrong_pins_links_to_its_answer() {
    for code in ["pin-paused: 45", "pin-pause-near: 3"] {
        let note = &notes_for(&[reported(code, "warning", "x")], true)[0];
        let (_, _, body, _) = received(note, &["body", SHOWS_LINKS]);
        assert_eq!(
            body,
            format!(
                "{} <a href=\"https://linuxhello.github.io/questions.html#pin-paused\">More information</a>",
                note.body
            )
        );
    }
}

#[test]
fn a_desktop_that_cannot_show_links_gets_the_text_alone() {
    let note = &notes_for(&[reported("pin-paused: 45", "warning", "x")], true)[0];
    assert_eq!(received(note, &["body", "body-markup"]).2, note.body);
}

#[test]
fn other_notifications_have_no_link() {
    for (code, severity) in [
        ("pin-expires-soon: 5", "warning"),
        ("pin-expired", "warning"),
        ("tpm-cleared", "severe"),
    ] {
        let notes = notes_for(
            &[reported(code, severity, "The Agent's own sentence.")],
            true,
        );
        assert_eq!(notes[0].answer, None, "{code}");
    }
}

#[test]
fn the_link_is_one_that_the_windows_open_too() {
    let list = include_str!("../../../../../plasma/linuxhello-plasma/src/answers.rs");
    let (page, name) = PIN_PAUSED_ANSWER
        .split_once('#')
        .expect("the address has an anchor");
    assert!(list.contains(&format!("const PAGE: &str = \"{page}\";")));
    assert!(list.contains(&format!("    \"{name}\",\n")));
}

/// Sends the screen locker's signal that the screen is `locked`, from `connection`.
fn tell_the_lock(connection: &Connection, locked: bool) {
    futures_lite::future::block_on(connection.emit_signal(
        None::<&str>,
        "/org/freedesktop/ScreenSaver",
        "org.freedesktop.ScreenSaver",
        "ActiveChanged",
        &locked,
    ))
    .expect("send the signal");
}

#[test]
fn the_screens_unlock_is_heard_and_its_lock_is_not() {
    use futures_lite::future::{block_on, poll_once};
    let (mut daemon, address) = test_bus();
    let locker = block_on(
        zbus::connection::Builder::address(address.as_str())
            .name("org.freedesktop.ScreenSaver")
            .build(),
    )
    .expect("be the screen locker");
    let stranger = block_on(zbus::connection::Builder::address(address.as_str()).build())
        .expect("be another program");
    let mut unlocks =
        block_on(SessionNotifier::on_bus(address).unlocks()).expect("listen for unlocks");

    // Neither the lock nor another program's signal is an unlock.
    tell_the_lock(&locker, true);
    tell_the_lock(&stranger, false);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(block_on(poll_once(unlocks.next())), None);

    tell_the_lock(&locker, false);
    assert!(block_on(unlocks.next()));

    let _ = daemon.kill();
    let _ = daemon.wait();
    assert!(
        !block_on(unlocks.next()),
        "the end of the bus ends the wait"
    );
}

#[test]
fn wrong_pins_are_said_once() {
    let untold = || reported("wrong-pins: 8,4000,8800", "warning", "x");
    let host = Scripted::new(Some(vec![untold()]));
    let mut shown = Shown::default();
    assert_eq!(run(&host, &mut shown), 0);
    assert_eq!(shown.notes.len(), 1, "{:?}", shown.notes);
    let note = &shown.notes[0];
    assert_eq!(note.summary, "Somebody typed wrong PINs");
    assert_eq!(
        note.body,
        "8 wrong PINs were typed for your account, the last one 20 minutes ago. Was that not you? If somebody may have seen your PIN, choose a new one. Linux Hello in the system settings shows when."
    );
    assert_eq!(host.1.get(), 1, "the Agent hears that it was told");
    // Told already: the Agent says so with the severity, and nothing is shown, also at an unlock.
    let told = Scripted::new(Some(vec![reported("wrong-pins: 8,4000,8800", "info", "x")]));
    let mut nothing = Shown::default();
    assert_eq!(run(&told, &mut nothing), 0);
    Told::default().after_an_unlock(&told, &mut nothing);
    assert!(nothing.notes.is_empty() && told.1.get() == 0);
    // At an unlock it is news too. A desktop that does not take it leaves it for the next time.
    let mut refusing = Shown {
        refuse: true,
        ..Shown::default()
    };
    let host = Scripted::new(Some(vec![untold()]));
    Told::default().after_an_unlock(&host, &mut refusing);
    assert_eq!((refusing.notes.len(), host.1.get()), (1, 0));
    Told::default().after_an_unlock(&host, &mut Shown::default());
    assert_eq!(host.1.get(), 1);
}

#[test]
fn the_last_wrong_pin_is_said_in_minutes_hours_or_days() {
    for (seconds, said) in [
        (0, "less than a minute ago"),
        (59, "less than a minute ago"),
        (60, "1 minute ago"),
        (7199, "119 minutes ago"),
        (7200, "2 hours ago"),
        (172_799, "47 hours ago"),
        (172_800, "2 days ago"),
    ] {
        assert_eq!(ago_in_words(seconds), said);
    }
}
