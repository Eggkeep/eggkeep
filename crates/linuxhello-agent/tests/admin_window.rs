//! polkit's administrator window, KDE's "Authentication Required" (ADR-0027, amendment of 2026-12-29, second part;
//! #799), on a real private bus with a fake polkit, a fake logind and a real PIN method, PIN socket and PIN lock: it
//! takes the PIN or a finger, except while the Agent itself waits for the account password. The real polkit and KDE's
//! window are not in this test. Needs the `dbus-daemon` binary (package `dbus-daemon`).

mod common;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::pin::{pin_extras, private_dir, send_pin};
use common::{call, connect, is_error, my_uid, next_within, pid, run, signals, Daemon};
use linuxhello_agent::bus::logind::{Locality, SessionProbe};
use linuxhello_agent::bus::polkit::Polkit;
use linuxhello_agent::bus::{serve_with_extras, Extras, MethodFactory};
use linuxhello_agent::methods::pin::PinMethod;
use linuxhello_agent::orchestrator::{Cancel, Method, MethodEnd};
use linuxhello_agent::passkeylist::Locks;
use linuxhello_agent::pinlock::service::{wall_clock_seconds, LockStatus, PinLockService};
use linuxhello_agent::pinsocket::REPLY_ACCEPTED;
use linuxhello_agent::policy::user_store::UserPolicyStore;
use linuxhello_agent::state::Config;
use linuxhello_agent::unlock::UnlockEvent;
use linuxhello_dbus::AuthMethod;
use zbus::connection::Builder;
use zbus::{Connection, OwnedVariant};

/// A polkit whose window stays open until the test answers it; then it says no.
struct Authority {
    /// The actions it was asked about.
    asked: Arc<Mutex<Vec<String>>>,
    /// Set when the person has answered.
    answered: Arc<AtomicBool>,
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl Authority {
    async fn check_authorization(
        &self,
        _subject: (String, HashMap<String, OwnedVariant>),
        action: String,
        _details: HashMap<String, String>,
        _flags: u32,
        _cancel: String,
    ) -> (bool, bool, HashMap<String, String>) {
        self.asked.lock().unwrap().push(action);
        while !self.answered.load(Ordering::SeqCst) {
            async_io::Timer::after(Duration::from_millis(10)).await;
        }
        (false, false, HashMap::new())
    }
}

/// Where the person is; the program that asks is always at this machine.
struct PersonIs(Locality);

/// A person who is there until a test says that they left, and the program that asks with them.
#[derive(Default)]
struct UntilTheyLeave(AtomicBool);

impl SessionProbe for UntilTheyLeave {
    fn locality(&self, _pid: u32, _subject: u32) -> Locality {
        if self.0.load(Ordering::SeqCst) {
            Locality::Inactive
        } else {
            Locality::Local
        }
    }
    fn person(&self, subject: u32) -> Locality {
        self.locality(0, subject)
    }
    fn lock_screen(&self, _pid: u32, _subject: u32) -> Locality {
        Locality::Local
    }
}

/// A sensor that recognises the person once a test says so.
struct TouchedWhen(Arc<AtomicBool>);

impl Method for TouchedWhen {
    fn kind(&self) -> AuthMethod {
        AuthMethod::Fingerprint
    }
    fn available(&self) -> bool {
        true
    }
    fn run(&mut self, cancel: &Cancel) -> MethodEnd {
        while !cancel.is_cancelled() {
            if self.0.load(Ordering::SeqCst) {
                return MethodEnd::Success;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        MethodEnd::Cancelled
    }
}

impl SessionProbe for PersonIs {
    fn locality(&self, _pid: u32, _subject: u32) -> Locality {
        Locality::Local
    }
    fn person(&self, _subject: u32) -> Locality {
        self.0
    }
    fn lock_screen(&self, _pid: u32, _subject: u32) -> Locality {
        self.0
    }
}

/// A sensor that waits until it is told to stop.
struct Sensor(AuthMethod);

impl Method for Sensor {
    fn kind(&self) -> AuthMethod {
        self.0
    }
    fn available(&self) -> bool {
        true
    }
    fn run(&mut self, cancel: &Cancel) -> MethodEnd {
        while !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(20));
        }
        MethodEnd::Cancelled
    }
}

/// The Agent with everything around it.
struct World {
    daemon: Daemon,
    asked: Arc<Mutex<Vec<String>>>,
    answered: Arc<AtomicBool>,
    lock: Arc<PinLockService>,
    pin_socket: PathBuf,
    _alive: [Connection; 2],
    _dir: tempfile::TempDir,
}

/// A world in which the person is where `person` says.
async fn world(person: Locality) -> World {
    let daemon = Daemon::start();
    let dir = private_dir();
    let (asked, answered) = (Arc::default(), Arc::default());
    let authority = Authority {
        asked: Arc::clone(&asked),
        answered: Arc::clone(&answered),
    };
    let polkit = Builder::address(daemon.address.as_str())
        .name("org.freedesktop.PolicyKit1")
        .serve_at("/org/freedesktop/PolicyKit1/Authority", authority)
        .build()
        .await
        .expect("serve the fake polkit");
    let (extras, pin_socket) = pin_extras(dir.path());
    let lock = extras.pin_lock.clone().unwrap();
    let methods: MethodFactory = {
        let inbox = Arc::clone(&extras.pin_change.as_ref().unwrap().inbox);
        let verifier = extras.pin_verifier.clone().unwrap();
        let lock = Arc::clone(&lock);
        Arc::new(move |subject, target, _context| {
            let (lock, verifier) = (Arc::clone(&lock), Arc::clone(&verifier));
            let clock = wall_clock_seconds;
            let pin = PinMethod::for_prompt(subject, target.clone(), &inbox, lock, verifier, clock)
                .expect("the prompt has no other wait");
            vec![
                Box::new(pin) as Box<dyn Method>,
                Box::new(Sensor(AuthMethod::Fingerprint)),
                Box::new(Sensor(AuthMethod::Face)),
            ]
        })
    };
    let agent = serve_with_extras(
        Builder::address(daemon.address.as_str()),
        Config::new(vec![]),
        Some(UserPolicyStore::new(dir.path().join("users"))),
        Extras {
            polkit: Some(Polkit::on_bus(daemon.address.clone())),
            session_probe: Some(Arc::new(PersonIs(person))),
            methods: Some(methods),
            ..extras
        },
    )
    .await
    .expect("serve the Agent");
    World {
        daemon,
        asked,
        answered,
        lock,
        pin_socket,
        _alive: [polkit, agent],
        _dir: dir,
    }
}

impl World {
    /// Waits until polkit was asked `count` times in all.
    async fn polkit_was_asked(&self, count: usize) {
        for _ in 0..500 {
            if self.asked.lock().unwrap().len() >= count {
                return;
            }
            async_io::Timer::after(Duration::from_millis(10)).await;
        }
        panic!("polkit was not asked {count} times");
    }
}

/// Opens and subscribes to a prompt named `name` for the caller; returns its id.
async fn prompt(client: &Connection, name: &str) -> String {
    let id = pid(name);
    let subject = i64::from(my_uid());
    call(client, "OpenPrompt", &(id.as_str(), subject))
        .await
        .expect("open");
    call(client, "Subscribe", &(id.as_str(),))
        .await
        .expect("subscribe");
    id
}

/// Asks for `context` on a new prompt `name`: the methods offered, sorted, or `None` when the Agent is `Unavailable`.
/// The prompt is closed again.
async fn offered(client: &Connection, name: &str, context: &str) -> Option<Vec<String>> {
    let id = prompt(client, name).await;
    let mut heard = signals(client, "MethodsAvailable").await;
    let started = call(client, "Authenticate", &(id.as_str(), context)).await;
    let methods = if started.is_ok() {
        let note = next_within(&mut heard, 5_000).await.expect("the methods");
        let (_, mut methods): (String, Vec<String>) = note.body().deserialize().unwrap();
        methods.sort();
        Some(methods)
    } else {
        let unavailable = "io.github.LinuxHello.Error.Unavailable";
        assert!(is_error(&started, unavailable), "{started:?}");
        None
    };
    call(client, "ClosePrompt", &(id.as_str(),))
        .await
        .expect("close");
    methods
}

/// Waits until the administrator window is offered a method again.
async fn the_window_has_methods_again(client: &Connection) {
    for n in 0..50 {
        if offered(client, &format!("again-{n}"), "admin-window")
            .await
            .is_some()
        {
            return;
        }
        async_io::Timer::after(Duration::from_millis(100)).await;
    }
    panic!("the administrator window gets no method any more");
}

/// P-100: see `docs/security/properties.md`.
#[test]
fn the_admin_window_takes_the_pin() {
    run(async {
        let world = world(Locality::Local).await;
        let client = connect(&world.daemon).await;
        // What `sudo` offers: no face without the administrator's word.
        assert_eq!(
            offered(&client, "window", "admin-window").await.unwrap(),
            ["fingerprint", "pin"]
        );
        for (name, pin, result) in [("wrong", b"9999", "failure"), ("right", b"1234", "success")] {
            let id = prompt(&client, name).await;
            let mut ends = signals(&client, "Result").await;
            call(&client, "Authenticate", &(id.as_str(), "admin-window"))
                .await
                .expect("authenticate");
            call(&client, "ExpectPin", &(id.as_str(),))
                .await
                .expect("announce the PIN");
            assert_eq!(send_pin(&world.pin_socket, pin), REPLY_ACCEPTED);
            // A wrong PIN leaves the finger waiting, so closing the prompt ends that attempt.
            let end = next_within(&mut ends, if result == "success" { 5_000 } else { 500 }).await;
            let said = end.map(|end| {
                let body = end.body();
                let (_, result, _, _): (String, String, String, u32) = body.deserialize().unwrap();
                result
            });
            assert_eq!(said.as_deref() == Some("success"), result == "success");
            let _ = call(&client, "ClosePrompt", &(id.as_str(),)).await;
        }
    });
}

/// P-100: see `docs/security/properties.md`.
#[test]
fn while_the_agent_waits_for_the_password_the_admin_window_gets_no_method() {
    run(async {
        for (member, action) in [
            ("Reset", "io.github.LinuxHello.reset"),
            ("EndPinLock", "io.github.LinuxHello.end-pin-lock"),
        ] {
            let world = world(Locality::Local).await;
            let client = connect(&world.daemon).await;
            if member == "EndPinLock" {
                for _ in 0..3 {
                    let now = wall_clock_seconds();
                    world.lock.record_failure(my_uid(), now).unwrap();
                }
            }
            assert!(offered(&client, "before", "admin-window").await.is_some());
            let id = prompt(&client, "page").await;
            let mut ends = signals(&client, "Result").await;
            call(&client, member, &(id.as_str(),))
                .await
                .expect("it starts");
            world.polkit_was_asked(1).await;
            assert_eq!(*world.asked.lock().unwrap(), [action]);
            // The window for this question, and any other while it is open.
            for name in ["first", "second"] {
                assert_eq!(offered(&client, name, "admin-window").await, None);
            }
            // `sudo` in a terminal is another question and goes on as before.
            assert!(offered(&client, "terminal", "sudo").await.is_some());
            world.answered.store(true, Ordering::SeqCst);
            next_within(&mut ends, 5_000).await.expect("the call ends");
            assert!(offered(&client, "after", "admin-window").await.is_some());
            if member == "EndPinLock" {
                let status = world.lock.status_of(my_uid(), wall_clock_seconds());
                assert_ne!(status, LockStatus::Unlocked, "polkit said no");
            }
        }
    });
}

/// P-100: see `docs/security/properties.md`.
#[test]
fn the_wait_ends_when_the_caller_leaves() {
    run(async {
        let world = world(Locality::Local).await;
        let window = connect(&world.daemon).await;
        // A page that closes its prompt, then one that crashes: polkit never answers either.
        let page = connect(&world.daemon).await;
        let id = prompt(&page, "closed").await;
        call(&page, "Reset", &(id.as_str(),)).await.expect("starts");
        world.polkit_was_asked(1).await;
        assert_eq!(offered(&window, "one", "admin-window").await, None);
        call(&page, "ClosePrompt", &(id.as_str(),))
            .await
            .expect("close");
        the_window_has_methods_again(&window).await;

        let id = prompt(&page, "crashed").await;
        call(&page, "Reset", &(id.as_str(),)).await.expect("starts");
        world.polkit_was_asked(2).await;
        assert_eq!(offered(&window, "two", "admin-window").await, None);
        page.close().await.expect("the page leaves the bus");
        the_window_has_methods_again(&window).await;
    });
}

/// P-100: see `docs/security/properties.md`.
#[test]
fn a_remote_session_gets_no_method_in_the_admin_window() {
    run(async {
        for person in [
            Locality::Remote,
            Locality::NoSeat,
            Locality::Inactive,
            Locality::Unknown,
        ] {
            let world = world(person).await;
            let client = connect(&world.daemon).await;
            let methods = offered(&client, "window", "admin-window").await.unwrap();
            assert!(methods.is_empty(), "{person:?}: {methods:?}");
            // The rule is the window's own: `sudo` looks at the program that asks.
            assert!(!offered(&client, "sudo", "sudo").await.unwrap().is_empty());
        }
    });
}

/// How an attempt for `context` ends when `meanwhile` happens between its start and the touch. The touch comes only when
/// `touches`.
async fn ends_with(
    context: &str,
    touches: bool,
    meanwhile: impl FnOnce(&Locks, &UntilTheyLeave),
) -> String {
    let daemon = Daemon::start();
    let dir = private_dir();
    let (locks, person) = (
        Arc::new(Locks::default()),
        Arc::new(UntilTheyLeave::default()),
    );
    let touched = Arc::new(AtomicBool::new(false));
    let methods: MethodFactory = {
        let touched = Arc::clone(&touched);
        Arc::new(
            move |_, _, _| vec![Box::new(TouchedWhen(Arc::clone(&touched))) as Box<dyn Method>],
        )
    };
    let _agent = serve_with_extras(
        Builder::address(daemon.address.as_str()),
        Config::new(vec![]),
        Some(UserPolicyStore::new(dir.path().join("users"))),
        Extras {
            session_probe: Some(Arc::clone(&person) as Arc<dyn SessionProbe>),
            methods: Some(methods),
            locks: Some(Arc::clone(&locks)),
            ..Extras::default()
        },
    )
    .await
    .expect("serve the Agent");
    let client = connect(&daemon).await;
    let id = prompt(&client, "waits").await;
    let mut started = signals(&client, "MethodsAvailable").await;
    let mut ends = signals(&client, "Result").await;
    call(&client, "Authenticate", &(id.as_str(), context))
        .await
        .expect("authenticate");
    next_within(&mut started, 5_000).await.expect("it waits");
    meanwhile(&locks, &person);
    touched.store(touches, Ordering::SeqCst);
    let end = next_within(&mut ends, 5_000).await.expect("it ends");
    let (_, result, _, _): (String, String, String, u32) = end.body().deserialize().unwrap();
    result
}

/// P-103 (R-35): the finger that opens the locked screen must not answer what waits behind it.
#[test]
fn a_lock_ends_a_waiting_sudo_and_no_touch_counts_for_it() {
    run(async {
        for context in ["sudo", "session", "admin-window"] {
            let nothing = |_: &Locks, _: &UntilTheyLeave| {};
            assert_eq!(ends_with(context, true, nothing).await, "success");
            let lock = |locks: &Locks, _: &UntilTheyLeave| {
                locks.hear(UnlockEvent::Locked {
                    uid: Some(my_uid()),
                });
            };
            // At once, so that the lock screen gets the reader, and as a failure: `sudo` asks again.
            assert_eq!(ends_with(context, false, lock).await, "failure");
            assert_eq!(ends_with(context, true, lock).await, "failure");
        }
        // The lock screen's own prompt goes on.
        let lock = |locks: &Locks, _: &UntilTheyLeave| locks.note();
        assert_eq!(ends_with("unlock", true, lock).await, "success");
    });
}

/// P-103: see `docs/security/properties.md`.
#[test]
fn a_match_counts_only_while_the_person_is_still_at_the_unlocked_screen() {
    run(async {
        for context in ["sudo", "session", "admin-window"] {
            let leaves = |_: &Locks, person: &UntilTheyLeave| {
                person.0.store(true, Ordering::SeqCst);
            };
            assert_eq!(ends_with(context, true, leaves).await, "failure");
        }
    });
}
