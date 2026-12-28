//! After a start of the machine only the PIN signs in, and afterwards a finger or the face at the login or
//! lock screen opens the unlock window as the PIN does (ADR-0029, amendment of 2026-12-28; #829). The
//! Agent serves a real private `dbus-daemon`; the TPM's answers and the sensors are stand-ins. Needs the
//! `dbus-daemon` binary (package `dbus-daemon`).

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{call, connect, my_uid, next_within, pid, run, signals, Daemon};
use linuxhello_agent::bus::{serve_with_extras, Extras, MethodFactory};
use linuxhello_agent::orchestrator::{Cancel, Method, MethodEnd};
use linuxhello_agent::passkeylist::Locks;
use linuxhello_agent::policy::user_store::UserPolicyStore;
use linuxhello_agent::state::Config;
use linuxhello_agent::unlock::open::{Opener, Openings};
use linuxhello_agent::unlock::{CloseFault, Closer};
use linuxhello_dbus::AuthMethod;
use linuxhello_tpm_provider::wire::Auth;
use zbus::connection::Builder;

/// A TPM that says whether the PIN was typed since the start, and keeps whose windows were opened.
struct Tpm {
    typed: bool,
    opened: Mutex<Vec<u32>>,
}

impl Closer for Tpm {
    fn holders(&self) -> Vec<u32> {
        Vec::new()
    }
    fn close(&self, _: u32) -> Result<(), CloseFault> {
        Ok(())
    }
}

impl Opener for Tpm {
    fn pin_typed_since_start(&self, _: u32) -> bool {
        self.typed
    }
    fn open_after_match(&self, uid: u32) -> bool {
        self.opened.lock().unwrap().push(uid);
        true
    }
    fn open_with_pin(&self, _: u32, _: Auth) -> bool {
        false
    }
}

/// A method that signs in at once when it is `right`, and otherwise waits until it is cancelled.
struct Stand {
    kind: AuthMethod,
    right: bool,
}

impl Method for Stand {
    fn kind(&self) -> AuthMethod {
        self.kind
    }
    fn available(&self) -> bool {
        true
    }
    fn run(&mut self, cancel: &Cancel) -> MethodEnd {
        if self.right {
            return MethodEnd::Success;
        }
        while !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(10));
        }
        MethodEnd::Cancelled
    }
}

/// Signs in for `context` with the method `right`, on a machine where the PIN was typed since the start
/// or not. Returns the methods the Agent offered, how it ended (empty when it did not) and whose windows
/// were opened.
fn sign_in(typed: bool, context: &str, right: AuthMethod) -> (Vec<String>, String, Vec<u32>) {
    let daemon = Daemon::start();
    let tmp = tempfile::Builder::new()
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir()
        .unwrap();
    let tpm = Arc::new(Tpm {
        typed,
        opened: Mutex::new(Vec::new()),
    });
    let opener = Arc::clone(&tpm);
    run(async move {
        let methods: MethodFactory = Arc::new(move |_subject, _target, _context| {
            [AuthMethod::Pin, AuthMethod::Fingerprint, AuthMethod::Face]
                .map(|kind| {
                    let right = kind == right;
                    Box::new(Stand { kind, right }) as Box<dyn Method>
                })
                .into()
        });
        let _service = serve_with_extras(
            Builder::address(daemon.address.as_str()),
            Config::new(vec![]),
            Some(UserPolicyStore::new(tmp.path().join("users"))),
            Extras {
                methods: Some(methods),
                openings: Some(Openings::new(opener, Arc::new(Locks::default()))),
                ..Extras::default()
            },
        )
        .await
        .expect("serve the Agent");
        let client = connect(&daemon).await;
        let id = pid("p1");
        call(&client, "OpenPrompt", &(id.as_str(), i64::from(my_uid())))
            .await
            .expect("open the prompt");
        let mut offered = signals(&client, "MethodsAvailable").await;
        let mut ended = signals(&client, "Result").await;
        call(&client, "Subscribe", &(id.as_str(),))
            .await
            .expect("subscribe");
        call(&client, "Authenticate", &(id.as_str(), context))
            .await
            .expect("authenticate");
        let note = next_within(&mut offered, 5000)
            .await
            .expect("the methods are announced");
        let (_, methods): (String, Vec<String>) = note.body().deserialize().expect("the body");
        let result = match next_within(&mut ended, 1500).await {
            Some(note) => {
                let body = note.body();
                let (_, result, _, _): (String, String, String, u32) =
                    body.deserialize().expect("the result");
                result
            }
            None => String::new(),
        };
        // The window is opened after the person was let in.
        async_io::Timer::after(Duration::from_millis(200)).await;
        let opened = tpm.opened.lock().unwrap().clone();
        (methods, result, opened)
    })
}

#[test]
fn after_a_start_only_the_pin_signs_in() {
    for context in ["login", "unlock", "sudo"] {
        let (methods, result, opened) = sign_in(false, context, AuthMethod::Fingerprint);
        assert_eq!(methods, ["pin"], "{context}");
        assert_eq!(result, "", "a finger ends nothing for {context}");
        assert!(opened.is_empty());
    }
    let (_, result, _) = sign_in(false, "login", AuthMethod::Pin);
    assert_eq!(result, "success");
}

#[test]
fn a_match_at_the_login_or_lock_screen_opens_the_window() {
    for (context, method) in [
        ("login", AuthMethod::Fingerprint),
        ("unlock", AuthMethod::Fingerprint),
        ("unlock", AuthMethod::Face),
    ] {
        let (_, result, opened) = sign_in(true, context, method);
        assert_eq!(result, "success");
        assert_eq!(opened, [my_uid()], "{context} {method:?}");
    }
}

#[test]
fn a_match_for_sudo_opens_no_window() {
    let (methods, result, opened) = sign_in(true, "sudo", AuthMethod::Fingerprint);
    assert!(methods.contains(&"fingerprint".to_string()));
    assert_eq!(result, "success");
    assert!(opened.is_empty());
}

#[test]
fn a_right_pin_is_no_match() {
    let (_, result, opened) = sign_in(true, "unlock", AuthMethod::Pin);
    assert_eq!(result, "success");
    // The PIN method opens the window itself, with the PIN.
    assert!(opened.is_empty());
}
