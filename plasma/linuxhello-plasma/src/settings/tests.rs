//! Tests of the settings page's calls against a fake Agent on a private bus and a fake PIN socket.

use std::os::unix::net::UnixListener;
use std::sync::{Arc, Mutex};

use super::*;
use crate::testbus::Daemon;

/// The errors the fake Agent answers with, named as the Agent's are.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "io.github.LinuxHello.Error")]
enum FakeError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Denied(String),
    Unavailable(String),
    Damaged(String),
    InvalidArgument(String),
}

/// Every call the fake Agent got, as "Member args".
type Calls = Arc<Mutex<Vec<String>>>;

/// An Agent that answers the settings calls with fixed values and records every call.
struct FakeAgent {
    calls: Calls,
    deny_pin_state: bool,
    /// What `HasFace` answers; `None` is `Unavailable` (no face helper or no Howdy).
    face: Option<bool>,
    /// What `ListPasskeyWebsites` answers; `None` is `Damaged` (a list that cannot be trusted).
    websites: Option<Vec<String>>,
    /// The numbers of the passkeys `GetPasskeys` lists; `None` while the list is closed.
    passkeys: Arc<Mutex<Option<Vec<u32>>>>,
}

#[zbus::interface(name = "io.github.LinuxHello.Agent1")]
impl FakeAgent {
    async fn get_status(&self) -> Vec<(String, String, String)> {
        self.calls.lock().unwrap().push("GetStatus".into());
        vec![("tpm-cleared".into(), "severe".into(), "The TPM …".into())]
    }
    async fn get_pin_state(&self) -> Result<(bool, u64), FakeError> {
        self.calls.lock().unwrap().push("GetPinState".into());
        if self.deny_pin_state {
            Err(FakeError::Denied("no".into()))
        } else {
            Ok((true, 1_700_000_000))
        }
    }
    async fn get_pin_rules(&self) -> (u32, u32, Vec<String>, Vec<String>) {
        self.calls.lock().unwrap().push("GetPinRules".into());
        (6, 127, vec!["digit".into()], vec![])
    }
    async fn get_effective_policy(&self) -> (String, Vec<String>) {
        self.calls.lock().unwrap().push("GetEffectivePolicy".into());
        ("[context.sudo]\n".into(), vec!["context.login".into()])
    }
    async fn get_user_policy(&self) -> String {
        self.calls.lock().unwrap().push("GetUserPolicy".into());
        "# mine\n".into()
    }
    async fn set_user_policy(&self, id: &str, text: &str) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("SetUserPolicy {id} {text}"));
    }
    async fn open_prompt(&self, id: &str, subject: i64) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("OpenPrompt {id} {subject}"));
    }
    async fn subscribe(&self, id: &str) {
        self.calls.lock().unwrap().push(format!("Subscribe {id}"));
    }
    async fn change_pin(&self, id: &str) {
        self.calls.lock().unwrap().push(format!("ChangePin {id}"));
    }
    async fn set_pin(&self, id: &str) {
        self.calls.lock().unwrap().push(format!("SetPin {id}"));
    }
    async fn set_passkey_file(&self, id: &str) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("SetPasskeyFile {id}"));
    }
    async fn authenticate(&self, id: &str, context: &str) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("Authenticate {id} {context}"));
    }
    async fn expect_pin(&self, id: &str) {
        self.calls.lock().unwrap().push(format!("ExpectPin {id}"));
    }
    async fn close_prompt(&self, id: &str) {
        self.calls.lock().unwrap().push(format!("ClosePrompt {id}"));
    }
    async fn has_face(&self) -> Result<bool, FakeError> {
        self.calls.lock().unwrap().push("HasFace".into());
        self.face
            .ok_or_else(|| FakeError::Unavailable("no Howdy".into()))
    }
    async fn enrol_face(&self, id: &str) {
        self.calls.lock().unwrap().push(format!("EnrolFace {id}"));
    }
    async fn test_face(&self, id: &str) {
        self.calls.lock().unwrap().push(format!("TestFace {id}"));
    }
    async fn delete_face(&self, id: &str) {
        self.calls.lock().unwrap().push(format!("DeleteFace {id}"));
    }
    async fn list_fingerprints(&self) -> Vec<String> {
        self.calls.lock().unwrap().push("ListFingerprints".into());
        vec!["right-index-finger".into()]
    }
    async fn list_passkey_websites(&self) -> Result<Vec<String>, FakeError> {
        self.calls
            .lock()
            .unwrap()
            .push("ListPasskeyWebsites".into());
        self.websites
            .clone()
            .ok_or_else(|| FakeError::Damaged("the list".into()))
    }
    async fn open_passkey_list(&self, id: &str) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("OpenPasskeyList {id}"));
        *self.passkeys.lock().unwrap() = Some(vec![1, 2]);
    }
    async fn get_passkeys(
        &self,
        _id: &str,
    ) -> Result<Vec<(u32, String, String, String, u64)>, FakeError> {
        let open = self.passkeys.lock().unwrap().clone();
        Ok(open
            .ok_or_else(|| FakeError::Denied("closed".into()))?
            .into_iter()
            .map(|number| {
                // A name that would turn the writing direction and hide a part of itself.
                let name = format!("alice\u{202e}{number}\u{200b}");
                (number, "mail.example".into(), name, String::new(), 10)
            })
            .collect())
    }
    async fn delete_passkey(&self, id: &str, number: u32) -> Result<(), FakeError> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("DeletePasskey {id} {number}"));
        let mut open = self.passkeys.lock().unwrap();
        let list = open
            .as_mut()
            .ok_or_else(|| FakeError::Denied("closed".into()))?;
        let place = list
            .iter()
            .position(|n| *n == number)
            .ok_or_else(|| FakeError::InvalidArgument("gone".into()))?;
        list.remove(place);
        Ok(())
    }
    async fn enrol_fingerprint(&self, id: &str, finger: &str) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("EnrolFingerprint {id} {finger}"));
    }
    /// Refuses the finger "left-thumb", as the Agent does when the round has closed.
    async fn delete_fingerprint(&self, id: &str, finger: &str) -> Result<(), FakeError> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("DeleteFingerprint {id} {finger}"));
        if finger == "left-thumb" {
            return Err(FakeError::Denied("the round is closed".into()));
        }
        Ok(())
    }
    async fn open_enrolment(&self, id: &str) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("OpenEnrolment {id}"));
    }
    async fn test_fingerprint(&self, id: &str) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("TestFingerprint {id}"));
    }
    async fn end_pin_lock(&self, id: &str) {
        self.calls.lock().unwrap().push(format!("EndPinLock {id}"));
    }
    async fn reset(&self, id: &str) {
        self.calls.lock().unwrap().push(format!("Reset {id}"));
    }
}

/// The daemon, the fake Agent's connection, its record of calls, and a client connection.
async fn setup(daemon: &Daemon, deny_pin_state: bool) -> (Connection, Calls, Connection) {
    setup_with_face(daemon, deny_pin_state, Some(true)).await
}

/// The websites the fake Agent lists, unless a test says otherwise.
fn two_websites() -> Option<Vec<String>> {
    Some(vec!["bank.example".into(), "example.org".into()])
}

/// As [`setup`], with `HasFace` answering `face` (`None`: `Unavailable`).
async fn setup_with_face(
    daemon: &Daemon,
    deny_pin_state: bool,
    face: Option<bool>,
) -> (Connection, Calls, Connection) {
    setup_with(daemon, deny_pin_state, face, two_websites()).await
}

/// As [`setup_with_face`], with `ListPasskeyWebsites` answering `websites` (`None`: `Damaged`).
async fn setup_with(
    daemon: &Daemon,
    deny_pin_state: bool,
    face: Option<bool>,
    websites: Option<Vec<String>>,
) -> (Connection, Calls, Connection) {
    let calls: Calls = Arc::default();
    let agent = zbus::connection::Builder::address(daemon.address.as_str())
        .name(AGENT_BUS_NAME)
        .serve_at(
            AGENT_OBJECT_PATH,
            FakeAgent {
                calls: Arc::clone(&calls),
                deny_pin_state,
                face,
                websites,
                passkeys: Arc::default(),
            },
        )
        .build()
        .await
        .unwrap();
    let client = zbus::connection::Builder::address(daemon.address.as_str())
        .build()
        .await
        .unwrap();
    (agent, calls, client)
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn settings_read_only_the_callers_own_state() {
    let daemon = Daemon::start();
    futures_lite::future::block_on(async {
        let (_agent, calls, client) = setup(&daemon, false).await;
        let snapshot = read_all(&client).await;
        assert_eq!(snapshot.error, "");
        assert_eq!(snapshot.pin, r#"{"changedAt":1700000000,"set":true}"#);
        assert!(snapshot.status.contains("tpm-cleared"));
        assert!(snapshot.rules.contains(r#""min":6"#));
        assert!(snapshot.policy.contains("context.login"));
        assert_eq!(snapshot.user_policy, "# mine\n");
        assert_eq!(snapshot.face, r#"{"has":true}"#);
        assert_eq!(snapshot.fingers, r#"["right-index-finger"]"#);
        assert_eq!(snapshot.websites, r#"["bank.example","example.org"]"#);
        // No call names a user: the Agent answers each for the caller alone (ADR-0027).
        let calls = calls.lock().unwrap();
        assert_eq!(
            *calls,
            [
                "GetStatus",
                "GetPinState",
                "GetPinRules",
                "GetEffectivePolicy",
                "GetUserPolicy",
                "HasFace",
                "ListFingerprints",
                "ListPasskeyWebsites"
            ]
        );
    });
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn a_website_list_that_cannot_be_read_is_null_never_empty() {
    let daemon = Daemon::start();
    futures_lite::future::block_on(async {
        let (_agent, _calls, client) = setup_with(&daemon, false, Some(true), None).await;
        let snapshot = read_all(&client).await;
        assert_eq!(snapshot.websites, "null");
        // The page says so where it shows the list; the rest of the page works.
        assert_eq!(snapshot.error, "");
        assert_eq!(snapshot.fingers, r#"["right-index-finger"]"#);
    });
    let daemon = Daemon::start();
    futures_lite::future::block_on(async {
        let (_agent, _calls, client) = setup_with(&daemon, false, Some(true), Some(vec![])).await;
        assert_eq!(read_all(&client).await.websites, "[]");
    });
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn a_refused_call_is_shown_as_its_error_name() {
    let daemon = Daemon::start();
    futures_lite::future::block_on(async {
        let (_agent, _calls, client) = setup(&daemon, true).await;
        let snapshot = read_all(&client).await;
        assert_eq!(snapshot.error, "Denied");
        assert_eq!(snapshot.pin, "null");
        // One refusal hides nothing else.
        assert!(snapshot.status.contains("tpm-cleared"));
        assert_eq!(snapshot.user_policy, "# mine\n");
    });
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn saving_the_policy_sends_the_toml_unchanged_and_the_pin_only_over_the_pin_socket() {
    let daemon = Daemon::start();
    let dir = std::env::temp_dir().join(format!("lh-settings-policy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("pin.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let received: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    let got = Arc::clone(&received);
    let pins = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut frame = Vec::new();
        stream.read_to_end(&mut frame).unwrap();
        got.lock().unwrap().push(frame[2..].to_vec());
        stream.write_all(&[0]).unwrap();
    });
    futures_lite::future::block_on(async {
        let (agent, calls, client) = setup(&daemon, false).await;
        let text = "[context.sudo]\nmethods = [\"pin\"] # ünïcode\n";
        let answer = answer_when_called(agent, Arc::clone(&calls), "ExpectPin", ("success", ""));
        let outcome = write_policy_flow(
            &client,
            &socket,
            1000,
            text,
            Zeroizing::new(b"246810".to_vec()),
        )
        .await;
        let _agent = answer.join().unwrap();
        pins.join().unwrap();
        assert_eq!(outcome, Ok(()));
        assert_eq!(*received.lock().unwrap(), [b"246810".to_vec()]);
        let calls = calls.lock().unwrap();
        assert!(
            calls.iter().all(|c| !c.contains("246810")),
            "the PIN was on the bus: {calls:?}"
        );
        let members: Vec<&str> = calls.iter().map(|c| c.split(' ').next().unwrap()).collect();
        assert_eq!(
            members,
            [
                "OpenPrompt",
                "Subscribe",
                "SetUserPolicy",
                "ExpectPin",
                "ClosePrompt"
            ]
        );
        let set = calls
            .iter()
            .find(|c| c.starts_with("SetUserPolicy "))
            .unwrap();
        assert!(set.ends_with(&format!(" {text}")), "{set:?}");
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn a_pin_goes_only_over_the_pin_socket_and_never_on_the_bus() {
    let daemon = Daemon::start();
    let dir = std::env::temp_dir().join(format!("lh-settings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("pin.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    futures_lite::future::block_on(async {
        let (agent, calls, client) = setup(&daemon, false).await;
        // The fake PIN socket: records each PIN, accepts it, and after the second one the fake
        // Agent reports the prompt's result.
        let received: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
        let got = Arc::clone(&received);
        let record = Arc::clone(&calls);
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut frame = Vec::new();
                stream.read_to_end(&mut frame).unwrap();
                got.lock().unwrap().push(frame[2..].to_vec());
                stream.write_all(&[0]).unwrap();
            }
            let id = record
                .lock()
                .unwrap()
                .iter()
                .find_map(|c| {
                    c.strip_prefix("OpenPrompt ")
                        .map(|r| r.split(' ').next().unwrap().to_string())
                })
                .unwrap();
            futures_lite::future::block_on(agent.emit_signal(
                None::<&str>,
                AGENT_OBJECT_PATH,
                AGENT_INTERFACE,
                "Result",
                &(id.as_str(), "success", "", 0_u32),
            ))
            .unwrap();
            agent
        });
        let outcome = pin_flow(
            &client,
            &socket,
            1000,
            Some(Zeroizing::new(b"1357".to_vec())),
            Zeroizing::new(b"246810".to_vec()),
        )
        .await;
        let _agent = server.join().unwrap();
        assert_eq!(outcome, Ok(()));
        assert_eq!(
            *received.lock().unwrap(),
            [b"1357".to_vec(), b"246810".to_vec()]
        );
        let calls = calls.lock().unwrap();
        assert!(
            calls
                .iter()
                .all(|c| !c.contains("1357") && !c.contains("246810")),
            "a PIN was on the bus: {calls:?}"
        );
        let members: Vec<&str> = calls.iter().map(|c| c.split(' ').next().unwrap()).collect();
        assert_eq!(
            members,
            [
                "OpenPrompt",
                "Subscribe",
                "ChangePin",
                "ExpectPin",
                "ExpectPin",
                "ClosePrompt"
            ]
        );
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn setting_up_the_passkey_file_sends_both_secrets_only_over_the_pin_socket() {
    // As it was typed: nothing trims or normalises it.
    const PASSWORD: &str = " a pass phrase \u{e9} ";
    let daemon = Daemon::start();
    let dir = std::env::temp_dir().join(format!("lh-passkey-file-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("pin.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    futures_lite::future::block_on(async {
        let (agent, calls, client) = setup(&daemon, false).await;
        // The fake PIN socket: records each PIN, accepts it, and after the second one the fake
        // Agent reports the prompt's result.
        let received: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
        let got = Arc::clone(&received);
        let record = Arc::clone(&calls);
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut frame = Vec::new();
                stream.read_to_end(&mut frame).unwrap();
                got.lock().unwrap().push(frame[2..].to_vec());
                stream.write_all(&[0]).unwrap();
            }
            let id = record
                .lock()
                .unwrap()
                .iter()
                .find_map(|c| {
                    c.strip_prefix("OpenPrompt ")
                        .map(|r| r.split(' ').next().unwrap().to_string())
                })
                .unwrap();
            futures_lite::future::block_on(agent.emit_signal(
                None::<&str>,
                AGENT_OBJECT_PATH,
                AGENT_INTERFACE,
                "Result",
                &(id.as_str(), "success", "", 0_u32),
            ))
            .unwrap();
            agent
        });
        let outcome = passkey_file_flow(
            &client,
            &socket,
            1000,
            Zeroizing::new(b"1357".to_vec()),
            Zeroizing::new(PASSWORD.as_bytes().to_vec()),
        )
        .await;
        let _agent = server.join().unwrap();
        assert_eq!(outcome, Ok(()));
        assert_eq!(
            *received.lock().unwrap(),
            [b"1357".to_vec(), PASSWORD.as_bytes().to_vec()]
        );
        let calls = calls.lock().unwrap();
        assert!(
            calls
                .iter()
                .all(|c| !c.contains("1357") && !c.contains(PASSWORD)),
            "a secret was on the bus: {calls:?}"
        );
        let members: Vec<&str> = calls.iter().map(|c| c.split(' ').next().unwrap()).collect();
        assert_eq!(
            members,
            [
                "OpenPrompt",
                "Subscribe",
                "SetPasskeyFile",
                "ExpectPin",
                "ExpectPin",
                "ClosePrompt"
            ]
        );
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_page_is_told_only_whether_there_is_a_passkey_file() {
    let home = std::env::temp_dir().join(format!("lh-passkey-home-{}", std::process::id()));
    let file = home.join(PASSKEY_FILE);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let told = || passkey_file_json(Some(home.as_os_str()));
    assert_eq!(told(), r#"{"exists":false}"#);
    std::fs::write(&file, "not even a database").unwrap();
    assert_eq!(told(), r#"{"exists":true}"#);
    let _ = std::fs::remove_dir_all(&home);
    for unknown in [None, Some("".as_ref()), Some("relative".as_ref())] {
        assert_eq!(passkey_file_json(unknown), "null");
    }
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn a_machine_without_howdy_hides_the_face_sheet_and_nothing_else() {
    let daemon = Daemon::start();
    futures_lite::future::block_on(async {
        let (_agent, _calls, client) = setup_with_face(&daemon, false, None).await;
        let snapshot = read_all(&client).await;
        assert_eq!(snapshot.face, "null");
        // No page error: the rest of the page works without Howdy.
        assert_eq!(snapshot.error, "");
        assert_eq!(snapshot.pin, r#"{"changedAt":1700000000,"set":true}"#);
    });
}

/// Emits the `Result` of the prompt the fake Agent was opened with, once `member` was called.
fn answer_when_called(
    agent: Connection,
    calls: Calls,
    member: &'static str,
    result: (&'static str, &'static str),
) -> std::thread::JoinHandle<Connection> {
    steps_then_answer(agent, calls, member, Vec::new(), result)
}

/// As [`answer_when_called`], with the `EnrolProgress` signals `steps` before the `Result`.
fn steps_then_answer(
    agent: Connection,
    calls: Calls,
    member: &'static str,
    steps: Vec<(&'static str, u32)>,
    result: (&'static str, &'static str),
) -> std::thread::JoinHandle<Connection> {
    std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let id = loop {
            let found = {
                let calls = calls.lock().unwrap();
                let called = calls.iter().any(|c| c.starts_with(member));
                let id = calls.iter().find_map(|c| {
                    c.strip_prefix("OpenPrompt ")
                        .map(|r| r.split(' ').next().unwrap().to_string())
                });
                id.filter(|_| called)
            };
            if let Some(id) = found {
                break id;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{member} was not called"
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        for (step, done) in steps {
            futures_lite::future::block_on(agent.emit_signal(
                None::<&str>,
                AGENT_OBJECT_PATH,
                AGENT_INTERFACE,
                "EnrolProgress",
                &(id.as_str(), step, done, 0_u32),
            ))
            .unwrap();
        }
        futures_lite::future::block_on(agent.emit_signal(
            None::<&str>,
            AGENT_OBJECT_PATH,
            AGENT_INTERFACE,
            "Result",
            &(id.as_str(), result.0, result.1, 0_u32),
        ))
        .unwrap();
        agent
    })
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn testing_the_pin_is_a_sign_in_at_the_lock_screen_with_the_pin_only_on_the_socket() {
    let daemon = Daemon::start();
    let dir = std::env::temp_dir().join(format!("lh-test-pin-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("pin.sock");
    let _ = std::fs::remove_file(&path);
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let socket = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut frame = Vec::new();
        stream.read_to_end(&mut frame).unwrap();
        stream.write_all(&[REPLY_ACCEPTED]).unwrap();
        frame
    });
    futures_lite::future::block_on(async {
        let (agent, calls, client) = setup(&daemon, false).await;
        let answer = answer_when_called(
            agent,
            Arc::clone(&calls),
            "ExpectPin",
            ("failure", "not-recognised"),
        );
        let pin = Zeroizing::new(b"246810".to_vec());
        let outcome = test_pin_flow(&client, &path, 1000, pin).await;
        let _agent = answer.join().unwrap();
        assert_eq!(outcome, Err("failure: not-recognised".to_string()));
        let calls = calls.lock().unwrap().clone();
        assert!(calls
            .iter()
            .any(|c| c.starts_with("Authenticate ") && c.ends_with(" unlock")));
        assert!(!calls.iter().any(|c| c.contains("246810")));
        assert!(calls.last().unwrap().starts_with("ClosePrompt "));
    });
    assert_eq!(&socket.join().unwrap()[2..], b"246810");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn testing_the_face_asks_for_no_pin() {
    let daemon = Daemon::start();
    futures_lite::future::block_on(async {
        let (agent, calls, client) = setup(&daemon, false).await;
        let answer = answer_when_called(agent, Arc::clone(&calls), "TestFace", ("success", ""));
        let outcome = test_face_flow(&client, Path::new("/nonexistent/pin.sock"), 1000).await;
        let _agent = answer.join().unwrap();
        assert_eq!(outcome, Ok(()));
        let members: Vec<String> = calls
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.split(' ').next().unwrap().to_string())
            .collect();
        assert_eq!(
            members,
            ["OpenPrompt", "Subscribe", "TestFace", "ClosePrompt"]
        );
    });
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn a_reset_and_the_end_of_a_pin_lock_send_no_pin() {
    let daemon = Daemon::start();
    for member in ["Reset", "EndPinLock"] {
        futures_lite::future::block_on(async {
            let (agent, calls, client) = setup(&daemon, false).await;
            let answer = answer_when_called(agent, Arc::clone(&calls), member, ("cancelled", ""));
            let socket = Path::new("/nonexistent/pin.sock");
            let outcome = match member {
                "Reset" => reset_flow(&client, socket, 1000).await,
                _ => end_pin_lock_flow(&client, socket, 1000).await,
            };
            let _agent = answer.join().unwrap();
            assert_eq!(outcome, Err("cancelled: ".to_string()));
            let members: Vec<String> = calls
                .lock()
                .unwrap()
                .iter()
                .map(|c| c.split(' ').next().unwrap().to_string())
                .collect();
            assert_eq!(members, ["OpenPrompt", "Subscribe", member, "ClosePrompt"]);
        });
    }
}

#[test]
fn an_action_ends_when_the_person_cancels_it_and_not_before() {
    let stop = AtomicBool::new(false);
    futures_lite::future::block_on(async {
        assert_eq!(unless_stopped(&stop, async { Ok(()) }).await, Ok(()));
        stop.store(true, Ordering::Relaxed);
        let forever = core::future::pending::<Result<(), String>>();
        let ended = unless_stopped(&stop, forever).await;
        assert_eq!(ended, Err("cancelled: ".to_string()));
    });
}

#[test]
fn an_error_of_another_kind_is_unavailable() {
    assert_eq!(error_name(&zbus::Error::InvalidReply), "Unavailable");
}

/// Opens the list with the right PIN over a fake PIN socket, and gives the test the connection, the id of
/// the open prompt and the record of the calls.
fn with_open_list(name: &str, test: impl FnOnce(&Connection, &PromptId, &Calls, &Connection)) {
    let daemon = Daemon::start();
    let dir = std::env::temp_dir().join(format!("lh-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("pin.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let pins = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut frame = Vec::new();
        stream.read_to_end(&mut frame).unwrap();
        stream.write_all(&[0]).unwrap();
        frame[2..].to_vec()
    });
    let (agent, calls, client) = futures_lite::future::block_on(setup(&daemon, false));
    let answer = answer_when_called(agent, Arc::clone(&calls), "ExpectPin", ("success", ""));
    let pin = Zeroizing::new(b"246810".to_vec());
    let opened =
        futures_lite::future::block_on(open_passkeys_flow(&client, &socket, 1000, pin)).unwrap();
    let agent = answer.join().unwrap();
    assert_eq!(pins.join().unwrap(), b"246810");
    test(&client, &opened, &calls, &agent);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The members called since the fake Agent started, without their arguments.
fn members(calls: &Calls) -> Vec<String> {
    let calls = calls.lock().unwrap();
    assert!(calls.iter().all(|c| !c.contains("246810")), "{calls:?}");
    calls
        .iter()
        .map(|c| c.split(' ').next().unwrap().to_string())
        .collect()
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn the_names_of_a_passkey_reach_the_page_as_plain_text() {
    with_open_list("names", |client, prompt, calls, _agent| {
        assert_eq!(
            members(calls),
            ["OpenPrompt", "Subscribe", "OpenPasskeyList", "ExpectPin"],
            "the prompt stays open, and the PIN was not on the bus"
        );
        let json = futures_lite::future::block_on(read_passkeys(client, prompt)).unwrap();
        let rows: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(rows[0]["name"], "alice1");
        assert_eq!(rows[0]["website"], "mail.example");
        assert_eq!(rows[1]["number"], 2);
        assert_eq!(rows[1]["createdAt"], 10);
    });
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn a_deleted_passkey_leaves_the_page_and_closing_the_page_closes_the_list() {
    with_open_list("delete", |client, prompt, calls, _agent| {
        let (orders, taken) = mpsc::channel();
        orders.send(ListOrder::Delete(1)).unwrap();
        orders.send(ListOrder::Delete(1)).unwrap();
        drop(orders);
        let mut shown = Vec::new();
        futures_lite::future::block_on(hold_passkeys(
            client,
            prompt,
            &taken,
            Duration::from_millis(50),
            &mut |json: &str, word: &str| {
                shown.push((json.matches("number").count(), word.to_string()));
            },
        ));
        let expected = [
            (2, "open"),
            (1, "deleted"),
            (1, "InvalidArgument"),
            (0, "closed"),
        ];
        assert_eq!(shown, expected.map(|(n, word)| (n, word.to_string())));
        assert_eq!(members(calls).last().unwrap(), "ClosePrompt");
    });
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn the_names_leave_the_page_when_the_agent_closes_the_list() {
    with_open_list("closed", |client, prompt, _calls, agent| {
        let (_orders, taken) = mpsc::channel();
        let object = futures_lite::future::block_on(async {
            agent
                .object_server()
                .interface::<_, FakeAgent>(AGENT_OBJECT_PATH)
                .await
                .unwrap()
        });
        let list =
            futures_lite::future::block_on(async { Arc::clone(&object.get().await.passkeys) });
        let mut shown = Vec::new();
        futures_lite::future::block_on(hold_passkeys(
            client,
            prompt,
            &taken,
            Duration::from_millis(50),
            &mut |json: &str, word: &str| {
                // As when the screen locks: the Agent closes the list while the page shows it.
                *list.lock().unwrap() = None;
                shown.push((json.is_empty(), word.to_string()));
            },
        ));
        let expected = [(false, "open"), (true, "closed")];
        assert_eq!(
            shown,
            expected.map(|(empty, word)| (empty, word.to_string()))
        );
    });
}

/// What the fake Agent does when `member` is called: these steps, then this result.
type Answer = (
    &'static str,
    Vec<(&'static str, u32)>,
    (&'static str, &'static str),
);

/// Plays the Agent for one round: answers each call of `script` in turn. The PIN socket takes one PIN.
/// Returns what the page was told, the calls, and the PINs that came over the socket.
fn round(
    name: &str,
    script: Vec<Answer>,
    first: Change,
    then: Vec<Change>,
    quiet: Duration,
) -> (Vec<Told>, Vec<String>, Vec<Vec<u8>>) {
    let daemon = Daemon::start();
    let dir = std::env::temp_dir().join(format!("lh-round-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("pin.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let received: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    let got = Arc::clone(&received);
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let mut frame = Vec::new();
            stream.read_to_end(&mut frame).unwrap();
            got.lock().unwrap().push(frame[2..].to_vec());
            stream.write_all(&[REPLY_ACCEPTED]).unwrap();
        }
    });
    let mut told = Vec::new();
    let calls = futures_lite::future::block_on(async {
        let (agent, calls, client) = setup(&daemon, false).await;
        let seen = Arc::clone(&calls);
        let playing = std::thread::spawn(move || {
            let mut from = 0;
            for (member, steps, result) in script {
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                let id = loop {
                    let found = {
                        let calls = seen.lock().unwrap();
                        let at = calls[from..].iter().position(|c| c.starts_with(member));
                        at.map(|at| (from + at + 1, calls[from + at].clone()))
                    };
                    if let Some((next, call)) = found {
                        from = next;
                        break call.split(' ').nth(1).unwrap().to_string();
                    }
                    assert!(std::time::Instant::now() < deadline, "no {member}");
                    std::thread::sleep(Duration::from_millis(20));
                };
                let emit = |signal: &str, body: &dyn Fn() -> zbus::Result<()>| {
                    body().unwrap_or_else(|e| panic!("{signal}: {e}"));
                };
                for (step, done) in steps {
                    emit("EnrolProgress", &|| {
                        futures_lite::future::block_on(agent.emit_signal(
                            None::<&str>,
                            AGENT_OBJECT_PATH,
                            AGENT_INTERFACE,
                            "EnrolProgress",
                            &(id.as_str(), step, done, 0_u32),
                        ))
                    });
                }
                emit("Result", &|| {
                    futures_lite::future::block_on(agent.emit_signal(
                        None::<&str>,
                        AGENT_OBJECT_PATH,
                        AGENT_INTERFACE,
                        "Result",
                        &(id.as_str(), result.0, result.1, 0_u32),
                    ))
                });
            }
            agent
        });
        let (orders, taken) = mpsc::channel();
        for change in then {
            orders.send(change).unwrap();
        }
        let pin = Zeroizing::new(b"246810".to_vec());
        let stop = AtomicBool::new(false);
        round::hold(
            &client,
            &socket,
            1000,
            pin,
            Some(first),
            &taken,
            &stop,
            quiet,
            &mut |what| told.push(what),
        )
        .await;
        drop(orders);
        let _agent = playing.join().unwrap();
        let calls = calls.lock().unwrap().clone();
        calls
    });
    let _ = std::fs::remove_dir_all(&dir);
    let received = received.lock().unwrap().clone();
    (told, calls, received)
}

/// A short wait for the next change.
const SHORT: Duration = Duration::from_millis(200);

/// The names of the members that were called.
fn names(calls: &[String]) -> Vec<&str> {
    calls.iter().map(|c| c.split(' ').next().unwrap()).collect()
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn a_round_sends_one_pin_for_several_changes_and_only_over_the_pin_socket() {
    let done = ("success", "");
    let thumb = || Change::RecordFinger("right-thumb".into());
    let index = || Change::DeleteFinger("right-index-finger".into());
    let (told, calls, pins) = round(
        "several",
        vec![
            ("ExpectPin", vec![], done),
            ("EnrolFingerprint", vec![], done),
            ("DeleteFingerprint", vec![], done),
            ("EnrolFace", vec![], ("failure", "no-face")),
            ("DeleteFace", vec![], done),
        ],
        thumb(),
        vec![index(), Change::RecordFace, Change::DeleteFace],
        SHORT,
    );
    assert_eq!(
        told,
        [
            Told::Open,
            Told::Ended(thumb(), Ok(())),
            Told::Ended(index(), Ok(())),
            Told::Ended(Change::RecordFace, Err("failure: no-face".into())),
            Told::Ended(Change::DeleteFace, Ok(())),
            Told::Closed,
        ]
    );
    assert_eq!(pins, [b"246810".to_vec()], "one PIN for all of them");
    assert!(calls.iter().all(|c| !c.contains("246810")), "{calls:?}");
    assert_eq!(
        names(&calls),
        [
            "OpenPrompt",
            "Subscribe",
            "OpenEnrolment",
            "ExpectPin",
            "EnrolFingerprint",
            "DeleteFingerprint",
            "EnrolFace",
            "DeleteFace",
            "ClosePrompt"
        ]
    );
    assert!(calls[4].ends_with(" right-thumb"), "{calls:?}");
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn a_wrong_pin_opens_no_round_and_changes_nothing() {
    let (told, calls, _) = round(
        "wrong",
        vec![("ExpectPin", vec![], ("failure", "not-recognised"))],
        Change::DeleteFace,
        vec![Change::DeleteFace],
        SHORT,
    );
    let why = Err("failure: not-recognised".to_string());
    assert_eq!(told, [Told::Ended(Change::DeleteFace, why)]);
    assert_eq!(
        names(&calls),
        [
            "OpenPrompt",
            "Subscribe",
            "OpenEnrolment",
            "ExpectPin",
            "ClosePrompt"
        ]
    );
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn a_round_that_the_agent_closed_asks_for_the_pin_again() {
    let done = ("success", "");
    let late = || Change::DeleteFinger("left-thumb".into());
    let (told, calls, _) = round(
        "late",
        vec![("ExpectPin", vec![], done), ("DeleteFace", vec![], done)],
        Change::DeleteFace,
        vec![late(), Change::RecordFace],
        SHORT,
    );
    assert_eq!(
        told,
        [
            Told::Open,
            Told::Ended(Change::DeleteFace, Ok(())),
            Told::Closed,
            Told::Ended(late(), Err("round-closed".into())),
        ]
    );
    // Nothing more was tried, and the prompt is closed.
    assert_eq!(names(&calls).last(), Some(&"ClosePrompt"));
    assert!(!names(&calls).contains(&"EnrolFace"));
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn each_touch_of_a_finger_recording_reaches_the_page() {
    let done = ("success", "");
    let thumb = || Change::RecordFinger("right-thumb".into());
    let steps = vec![("waiting", 0), ("passed", 1), ("lift", 1)];
    let (told, _, _) = round(
        "steps",
        vec![
            ("ExpectPin", vec![], done),
            ("EnrolFingerprint", steps, done),
        ],
        thumb(),
        vec![],
        SHORT,
    );
    assert_eq!(
        told,
        [
            Told::Open,
            Told::Step("waiting".into(), 0, 0),
            Told::Step("passed".into(), 1, 0),
            Told::Step("lift".into(), 1, 0),
            Told::Ended(thumb(), Ok(())),
            Told::Closed,
        ]
    );
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn testing_a_finger_asks_for_no_pin() {
    let daemon = Daemon::start();
    futures_lite::future::block_on(async {
        let (agent, calls, client) = setup(&daemon, false).await;
        let answer = answer_when_called(agent, Arc::clone(&calls), "TestFinger", ("success", ""));
        let socket = Path::new("/nonexistent/pin.sock");
        assert_eq!(test_finger_flow(&client, socket, 1000).await, Ok(()));
        let _agent = answer.join().unwrap();
        assert_eq!(
            names(&calls.lock().unwrap()),
            ["OpenPrompt", "Subscribe", "TestFingerprint", "ClosePrompt"]
        );
    });
}
