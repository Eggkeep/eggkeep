//! Tests of the PIN commands against a real Agent service on a private bus and a real PIN socket,
//! with an in-memory stand-in for the TPM. Needs `dbus-daemon`.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eggkeep_agent::bus::polkit::Polkit;
use eggkeep_agent::bus::{serve_with_extras, Extras, PinChange};
use eggkeep_agent::methods::pin::enrol::{PasskeyFiles, PinEnrolment};
use eggkeep_agent::methods::pin::tpm::EnrolError;
use eggkeep_agent::methods::pin::{PinInbox, PinVerifier, VerifyError};
use eggkeep_agent::pinlock::service::{Limits, PinLockService};
use eggkeep_agent::pinlock::store::PinLockFile;
use eggkeep_agent::pinsocket::PinSocket;
use eggkeep_agent::policy::user_store::UserPolicyStore;
use eggkeep_agent::state::Config;

use super::*;

/// A private bus, stopped when dropped.
struct Daemon {
    child: Child,
    address: String,
}

impl Daemon {
    fn start() -> Self {
        let mut child = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon must be installed");
        let stdout = child.stdout.take().unwrap();
        let mut address = String::new();
        BufReader::new(stdout).read_line(&mut address).unwrap();
        Self {
            child,
            address: address.trim().to_string(),
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A stand-in that keeps one PIN per user in memory.
#[derive(Default)]
struct Memory(Mutex<HashMap<u32, Vec<u8>>>);

impl PinEnrolment for Memory {
    fn has_pin(&self, uid: u32) -> bool {
        self.0.lock().unwrap().contains_key(&uid)
    }

    fn tpm_is_software(&self) -> Option<bool> {
        Some(false)
    }

    fn set(&self, uid: u32, pin: &[u8]) -> Result<(), EnrolError> {
        self.0.lock().unwrap().insert(uid, pin.to_vec());
        Ok(())
    }

    fn change(&self, uid: u32, old: &[u8], new: &[u8], _history: u32) -> Result<(), EnrolError> {
        let mut pins = self.0.lock().unwrap();
        match pins.get_mut(&uid) {
            Some(current) if current.as_slice() == old => {
                *current = new.to_vec();
                Ok(())
            }
            Some(_) => Err(EnrolError::WrongPin),
            None => Err(EnrolError::NotEnrolled),
        }
    }

    fn seal_file_password(
        &self,
        _uid: u32,
        _pin: &[u8],
        _password: eggkeep_tpm_provider::wire::Password,
    ) -> Result<(), EnrolError> {
        Ok(())
    }
}

impl PinVerifier for Memory {
    fn available(&self, uid: u32) -> bool {
        self.has_pin(uid)
    }

    fn verify(&self, uid: u32, pin: &[u8]) -> Result<bool, VerifyError> {
        Ok(self.0.lock().unwrap().get(&uid).is_some_and(|p| p == pin))
    }
}

/// A stand-in for the KeePassXC bridge: the password of the one file, once there is one.
#[derive(Default)]
struct OneFile(Mutex<Option<String>>);

impl PasskeyFiles for OneFile {
    fn set_up(&self, _uid: u32, password: Zeroizing<String>) -> bool {
        let mut file = self.0.lock().unwrap();
        *file.get_or_insert_with(|| password.to_string()) == *password
    }
}

impl eggkeep_agent::methods::pin::KeyProbe for Memory {
    fn key_loads(&self, _uid: u32) -> Option<bool> {
        None
    }

    fn pin_changed_at(&self, uid: u32) -> Option<u64> {
        self.has_pin(uid).then_some(1)
    }
}

/// PINs read from a list, in order.
struct Script(Vec<&'static [u8]>);

impl Pins for Script {
    fn read(&mut self, _label: &str) -> Option<Zeroizing<Vec<u8>>> {
        (!self.0.is_empty()).then(|| Zeroizing::new(self.0.remove(0).to_vec()))
    }
}

/// A polkit that says yes or no, as if the account password was right or not.
struct Authority(Arc<AtomicBool>);

#[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl Authority {
    fn check_authorization(
        &self,
        _subject: (String, HashMap<String, zbus::OwnedVariant>),
        _action: String,
        _details: HashMap<String, String>,
        _flags: u32,
        _cancel: String,
    ) -> (bool, bool, HashMap<String, String>) {
        (self.0.load(Ordering::SeqCst), false, HashMap::new())
    }
}

/// An Agent on a private bus, and a connection of the command to it.
struct World {
    _daemon: Daemon,
    _agent: Connection,
    _polkit: zbus::Connection,
    /// Whether polkit says yes.
    password: Arc<AtomicBool>,
    client: Connection,
    socket: std::path::PathBuf,
    memory: Arc<Memory>,
    file: Arc<OneFile>,
    uid: u32,
    dir: tempfile::TempDir,
}

fn world() -> World {
    world_with(false)
}

/// An Agent that answers `GetPinState` (`probe`) or cannot.
fn world_with(probe: bool) -> World {
    futures_lite::future::block_on(async {
        let daemon = Daemon::start();
        let dir = crate::private_tempdir();
        let uid = rustix::process::getuid().as_raw();
        let socket_path = dir.path().join("pin.sock");
        let socket = Arc::new(PinSocket::bind(&socket_path, uid).unwrap());
        let inbox = Arc::new(PinInbox::default());
        let sink = Arc::clone(&inbox);
        PinSocket::serve_forever(Arc::clone(&socket), move |s| {
            sink.deliver_to(&s.target, s.pin);
        });
        let lock = Arc::new(PinLockService::start(
            PinLockFile::new(dir.path().join("pinlock.toml"), uid),
            Limits {
                max_attempts: 2,
                lockout_secs: 600,
                max_lockout_secs: 86_400,
            },
        ));
        let memory = Arc::new(Memory::default());
        let file = Arc::new(OneFile::default());
        let password = Arc::new(AtomicBool::new(true));
        let polkit = zbus::connection::Builder::address(daemon.address.as_str())
            .name("org.freedesktop.PolicyKit1")
            .serve_at(
                "/org/freedesktop/PolicyKit1/Authority",
                Authority(Arc::clone(&password)),
            )
            .build()
            .await
            .unwrap();
        let agent = serve_with_extras(
            zbus::connection::Builder::address(daemon.address.as_str()),
            Config::new(vec![]),
            Some(UserPolicyStore::new(dir.path().join("users"))),
            Extras {
                pin_socket: Some(socket),
                pin_lock: Some(lock),
                pin_change: Some(PinChange {
                    inbox,
                    enrolment: Arc::clone(&memory) as Arc<dyn PinEnrolment>,
                }),
                pin_verifier: Some(Arc::clone(&memory) as Arc<dyn PinVerifier>),
                passkey_files: Some(Arc::clone(&file) as Arc<dyn PasskeyFiles>),
                key_probe: probe
                    .then(|| Arc::clone(&memory) as Arc<dyn eggkeep_agent::methods::pin::KeyProbe>),
                polkit: Some(Polkit::on_bus(daemon.address.clone())),
                ..Extras::default()
            },
        )
        .await
        .unwrap();
        let client = zbus::connection::Builder::address(daemon.address.as_str())
            .build()
            .await
            .unwrap();
        World {
            _daemon: daemon,
            _agent: agent,
            _polkit: polkit,
            password,
            client,
            socket: socket_path,
            memory,
            file,
            uid,
            dir,
        }
    })
}

/// Runs the command with `pins` and returns the exit code and what it said.
fn command(w: &World, change: bool, pins: Vec<&'static [u8]>) -> (u8, String) {
    let mut out = Vec::new();
    let code = run(
        &w.client,
        &w.socket,
        w.uid,
        change,
        &mut Script(pins),
        &mut out,
    );
    (code, String::from_utf8(out).unwrap())
}

#[test]
fn pin_set_then_pin_change_work_end_to_end() {
    let w = world();
    let (code, said) = command(&w, false, vec![b"123456", b"123456"]);
    assert_eq!((code, said.lines().last()), (0, Some("Done.")));
    assert_eq!(w.memory.0.lock().unwrap()[&w.uid], b"123456");

    let (code, said) = command(&w, true, vec![b"123456", b"654321", b"654321"]);
    assert_eq!((code, said.lines().last()), (0, Some("Done.")));
    assert_eq!(w.memory.0.lock().unwrap()[&w.uid], b"654321");
}

/// P-104: without the account password there is no first PIN, and the person reads why.
#[test]
fn pin_set_says_that_the_account_password_is_missing() {
    let w = world();
    w.password.store(false, Ordering::SeqCst);
    let (code, said) = command(&w, false, vec![b"123456", b"123456"]);
    assert_eq!((code, said.lines().last()), (1, Some(NO_PASSWORD)));
    assert!(said.contains("Type your account password in the window that opens."));
    assert!(w.memory.0.lock().unwrap().is_empty());
}

#[test]
fn a_wrong_current_pin_is_said_and_changes_nothing() {
    let w = world();
    w.memory.set(w.uid, b"123456").unwrap();
    let (code, said) = command(&w, true, vec![b"000000", b"654321", b"654321"]);
    assert_eq!(code, 1);
    assert!(said.contains("current PIN is wrong"), "{said}");
    assert_eq!(w.memory.0.lock().unwrap()[&w.uid], b"123456");
}

#[test]
fn two_different_new_pins_send_nothing() {
    let w = world();
    let (code, said) = command(&w, false, vec![b"123456", b"123457"]);
    assert_eq!(code, 1);
    assert!(said.contains("not the same"), "{said}");
    assert!(!w.memory.has_pin(w.uid));
}

#[test]
fn a_set_for_a_user_who_has_a_pin_says_to_use_pin_change() {
    // With GetPinState (nothing is asked), and without it (the Agent's refusal is put in words).
    for probe in [true, false] {
        let w = world_with(probe);
        w.memory.set(w.uid, b"123456").unwrap();
        let mut pins = vec![&b"654321"[..], &b"654321"[..]];
        if probe {
            pins.clear();
        }
        let (code, said) = command(&w, false, pins);
        assert_eq!(code, 1);
        assert!(said.contains("already has a PIN"), "{probe}: {said}");
        assert!(said.contains("eggkeep-ctl pin change"), "{probe}: {said}");
        assert!(!said.contains("InvalidArgument"), "{probe}: {said}");
        assert_eq!(w.memory.0.lock().unwrap()[&w.uid], b"123456");
    }
}

#[test]
fn a_change_without_a_pin_says_to_use_pin_set() {
    let w = world_with(true);
    let (code, said) = command(&w, true, vec![]);
    assert_eq!(code, 1);
    assert!(said.contains("no PIN yet"), "{said}");
    assert!(said.contains("eggkeep-ctl pin set"), "{said}");
}

#[test]
fn the_rules_are_shown_before_the_first_pin() {
    let w = world();
    let (_, said) = command(&w, false, vec![]);
    assert_eq!(
        said.lines().next(),
        Some("A PIN has 6 to 127 characters, with at least a digit."),
        "{said}"
    );
}

#[test]
fn a_pin_that_breaks_a_rule_is_refused_by_name_and_not_sent() {
    let w = world();
    let (code, said) = command(&w, false, vec![b"12345", b"12345"]);
    assert_eq!(code, 1);
    assert!(said.contains("too short: it needs at least 6"), "{said}");
    let (code, said) = command(&w, false, vec![b"abcdefg", b"abcdefg"]);
    assert_eq!(code, 1);
    assert!(said.contains("needs a digit"), "{said}");
    assert!(!w.memory.has_pin(w.uid));
}

#[test]
fn the_rule_check_agrees_with_the_agent() {
    use eggkeep_agent::methods::pin::enrol::rules_ok;
    use eggkeep_agent::policy::view::PinRules;
    let kinds = ["digits", "lowercase", "uppercase", "special"];
    let settings = ["required", "allowed", "disallowed"];
    let samples: [&[u8]; 8] = [
        b"123456",
        b"12345",
        b"abcdef1",
        b"ABCDEF1",
        b"a b c 1",
        b"\xc3\xa9t\xc3\xa91234",
        b"1234567890123",
        b"Aa1!xyz",
    ];
    for setting in settings {
        for kind in kinds {
            let agent = PinRules {
                min_length: 6,
                max_length: 12,
                digits: if kind == "digits" { setting } else { "allowed" }.into(),
                lowercase: if kind == "lowercase" {
                    setting
                } else {
                    "allowed"
                }
                .into(),
                uppercase: if kind == "uppercase" {
                    setting
                } else {
                    "allowed"
                }
                .into(),
                special: if kind == "special" {
                    setting
                } else {
                    "allowed"
                }
                .into(),
                history: 0,
                expiry_days: None,
                lockout_attempts: 5,
                lockout_minutes: 1,
            };
            let ours = Rules {
                min_length: 6,
                max_length: 12,
                required: if setting == "required" {
                    vec![kind.into()]
                } else {
                    vec![]
                },
                disallowed: if setting == "disallowed" {
                    vec![kind.into()]
                } else {
                    vec![]
                },
            };
            for pin in samples {
                assert_eq!(
                    broken_rule(pin, &ours).is_none(),
                    rules_ok(pin, &agent),
                    "{kind} {setting} {:?}",
                    String::from_utf8_lossy(pin)
                );
            }
        }
    }
}

#[test]
fn a_pin_that_cannot_be_read_is_said_and_nothing_is_started() {
    let w = world();
    let (code, said) = command(&w, false, vec![]);
    assert_eq!(code, 1);
    assert!(said.contains("No PIN was read"), "{said}");
}

#[test]
fn every_outcome_is_said_in_words_and_only_success_exits_zero() {
    assert_eq!(describe("success", "", 0, false), ("Done.".to_string(), 0));
    assert_eq!(describe("locked-out", "", 600, false).1, 1);
    assert!(describe("locked-out", "", 600, false)
        .0
        .contains("10 minutes"));
    assert!(describe("failure", "not-recognised", 0, false)
        .0
        .contains("wrong"));
    assert_eq!(describe("failure", "", 0, false).1, 1);
    assert_eq!(describe("something new", "", 0, false).1, 1);
}

/// `read_pin` over the bytes a terminal would send.
fn typed(bytes: &[u8]) -> Option<Vec<u8>> {
    read_pin(&mut &bytes[..]).map(|pin| pin.to_vec())
}

#[test]
fn a_pin_typed_at_the_terminal_ends_at_enter() {
    assert_eq!(typed(b"1234\n"), Some(b"1234".to_vec()));
    assert_eq!(typed(b"1234\r"), Some(b"1234".to_vec()));
    assert_eq!(
        typed(b"1234"),
        Some(b"1234".to_vec()),
        "end of input ends it too"
    );
}

#[test]
fn nothing_after_enter_is_read() {
    let input = b"1234\nsecond";
    let mut reader = &input[..];
    assert_eq!(
        read_pin(&mut reader).map(|p| p.to_vec()),
        Some(b"1234".to_vec())
    );
    assert_eq!(reader, b"second", "the bytes after Enter stay unread");
}

#[test]
fn ctrl_c_while_typing_a_pin_cancels_and_returns_nothing() {
    assert_eq!(typed(b"12\x0334\n"), None);
    assert_eq!(typed(b"\x03"), None);
}

#[test]
fn ctrl_d_on_an_empty_line_cancels() {
    assert_eq!(typed(b"\x04"), None);
}

#[test]
fn backspace_removes_the_last_character_whole() {
    assert_eq!(typed(b"125\x7f3\n"), Some(b"123".to_vec()));
    assert_eq!(typed(b"12\x08\x083\n"), Some(b"3".to_vec()));
    assert_eq!(
        typed(b"\x7f\x7f1\n"),
        Some(b"1".to_vec()),
        "backspace on nothing is nothing"
    );
    // "1é" then Backspace: both bytes of é go.
    assert_eq!(typed("1é\x7f2\n".as_bytes()), Some(b"12".to_vec()));
}

#[test]
fn a_pin_longer_than_the_agent_accepts_is_refused_not_cut() {
    let mut long = vec![b'7'; PIN_BYTES];
    long.push(b'\n');
    assert_eq!(
        typed(&long).map(|p| p.len()),
        Some(PIN_BYTES),
        "the limit itself fits"
    );
    let mut longer = vec![b'7'; PIN_BYTES + 1];
    longer.push(b'\n');
    assert_eq!(typed(&longer), None);
}

/// Runs `passkey-file` with `typed`; the file itself is there only when `there`.
fn passkey_file(w: &World, there: bool, typed: Vec<&'static [u8]>) -> (u8, String) {
    let file = w.dir.path().join("passkeys.kdbx");
    if there {
        std::fs::write(&file, "a file").unwrap();
    }
    passkey_file_at(w, &file, typed)
}

/// Runs `passkey-file` for the file at `file` with `typed`.
fn passkey_file_at(w: &World, file: &Path, typed: Vec<&'static [u8]>) -> (u8, String) {
    let mut out = Vec::new();
    let mut script = Script(typed);
    let code = run_passkey_file(&w.client, &w.socket, w.uid, file, &mut script, &mut out);
    assert!(script.0.is_empty(), "asked for too little: {out:?}");
    (code, String::from_utf8(out).unwrap())
}

#[test]
fn a_new_file_asks_for_the_password_twice_and_an_existing_one_once() {
    let w = world_with(true);
    w.memory.set(w.uid, b"123456").unwrap();
    let (code, said) = passkey_file(&w, false, vec![b"123456", b"a password", b"a password"]);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("There is no passkey file yet"), "{said}");
    assert!(
        said.contains("passkeys.kdbx") && said.contains("Done."),
        "{said}"
    );
    assert_eq!(w.file.0.lock().unwrap().as_deref(), Some("a password"));

    let (code, said) = passkey_file(&w, true, vec![b"123456", b"a password"]);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("Your passkey file is"), "{said}");
}

/// The permission bits of `path`.
fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_new_file_gets_the_folders_above_its_own() {
    let w = world_with(true);
    w.memory.set(w.uid, b"123456").unwrap();
    let share = w.dir.path().join(".local/share");
    let file = share.join("eggkeep/passkeys.kdbx");
    let typed: Vec<&[u8]> = vec![b"123456", b"a password", b"a password"];
    let (code, said) = passkey_file_at(&w, &file, typed);
    assert_eq!(code, 0, "{said}");
    assert_eq!(mode(&share), 0o700);
    assert_eq!(mode(share.parent().unwrap()), 0o700);
    // The file's own folder is the bridge's to make.
    assert!(!file.parent().unwrap().exists());
}

#[test]
fn an_existing_folder_keeps_its_mode() {
    let w = world_with(true);
    w.memory.set(w.uid, b"123456").unwrap();
    let local = w.dir.path().join(".local");
    std::fs::create_dir(&local).unwrap();
    std::fs::set_permissions(&local, std::fs::Permissions::from_mode(0o755)).unwrap();
    let file = local.join("share/eggkeep/passkeys.kdbx");
    let typed: Vec<&[u8]> = vec![b"123456", b"a password", b"a password"];
    let (code, said) = passkey_file_at(&w, &file, typed);
    assert_eq!(code, 0, "{said}");
    assert_eq!((mode(&local), mode(&local.join("share"))), (0o755, 0o700));
}

#[test]
fn a_folder_that_cannot_be_made_is_named_and_nothing_is_sent() {
    let w = world_with(true);
    w.memory.set(w.uid, b"123456").unwrap();
    let local = w.dir.path().join(".local");
    std::fs::write(&local, "a file where the folder should be").unwrap();
    let file = local.join("share/eggkeep/passkeys.kdbx");
    let typed: Vec<&[u8]> = vec![b"123456", b"a password", b"a password"];
    let (code, said) = passkey_file_at(&w, &file, typed);
    assert_eq!(code, 1);
    let folder = local.join("share");
    let expected = format!("The folder {} cannot be made", folder.display());
    assert!(said.contains(&expected), "{said}");
    assert!(said.contains("Nothing was changed."), "{said}");
    assert_eq!(*w.file.0.lock().unwrap(), None);
}

#[test]
fn a_mistyped_or_too_long_password_is_refused_here_and_not_sent() {
    let w = world_with(true);
    w.memory.set(w.uid, b"123456").unwrap();
    for (typed, expected) in [
        (vec![&b"123456"[..], b"one", b"two"], "not the same"),
        (vec![b"123456", &[b'a'; 129]], "1 to 128 bytes"),
        (vec![b"123456", b""], "1 to 128 bytes"),
        (vec![b"123456"], "No password was read"),
        (vec![], "No PIN was read"),
    ] {
        let (code, said) = passkey_file(&w, false, typed);
        assert_eq!(code, 1);
        assert!(said.contains(expected), "{said}");
    }
    assert_eq!(*w.file.0.lock().unwrap(), None);
}

#[test]
fn a_wrong_pin_and_a_wrong_password_are_told_apart() {
    let w = world_with(true);
    w.memory.set(w.uid, b"123456").unwrap();
    *w.file.0.lock().unwrap() = Some("a password".into());
    let (code, said) = passkey_file(&w, true, vec![b"000000", b"a password"]);
    assert_eq!(code, 1);
    assert!(said.contains("The PIN is wrong."), "{said}");
    let (code, said) = passkey_file(&w, true, vec![b"123456", b"another"]);
    assert_eq!(code, 1);
    assert!(said.contains("Your PIN was right"), "{said}");
}

#[test]
fn without_a_pin_the_command_says_to_set_one() {
    // With GetPinState nothing is asked; without it the Agent's refusal is put in words.
    for probe in [true, false] {
        let w = world_with(probe);
        let typed: Vec<&[u8]> = if probe {
            vec![]
        } else {
            vec![b"1", b"a", b"a"]
        };
        let (code, said) = passkey_file(&w, false, typed);
        assert_eq!(code, 1);
        assert!(said.contains("eggkeep-ctl pin set"), "{probe}: {said}");
    }
}

#[test]
fn a_software_tpm_is_named_as_the_reason() {
    for checked in [false, true] {
        let (text, code) = describe("failure", "software-tpm", 0, checked);
        assert_eq!(code, 1);
        assert!(text.starts_with("No PIN was set"), "{text}");
        assert!(
            text.ends_with("[methods]\nrequire_hardware_tpm = false"),
            "{text}"
        );
    }
}
