//! The fingerprint method against a fake `fprintd` on a real private bus: the calls it makes, in
//! which order, and how it maps what `fprintd` says. There is no fingerprint reader here; what a
//! real `fprintd` does is not tested.

mod common;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::pin::{pin_extras, private_dir, send_pin};
use common::{call, connect, is_error, my_uid, next_within, pid, run, signals, Daemon};
use linuxhello_agent::audit::{Audit, AuditSink, Event};
use linuxhello_agent::bus::{serve_with_extras, Extras, Fingerprints, PromptWindow};
use linuxhello_agent::methods::fingerprint::{FingerprintMethod, Fprintd};
use linuxhello_agent::methods::pin::{PinVerifier, VerifyError};
use linuxhello_agent::orchestrator::{Cancel, Method, MethodEnd};
use linuxhello_agent::passkey::window::WindowUnit;
use linuxhello_agent::passkeylist::Locks;
use linuxhello_agent::policy::user_store::UserPolicyStore;
use linuxhello_agent::promptpeer::PromptPeer;
use linuxhello_agent::state::Config;
use linuxhello_dbus::{EnrolStep, PromptReason, PromptResult};
use zbus::connection::Builder;
use zbus::fdo;
use zbus::object_server::SignalEmitter;
use zbus::{interface, OwnedObjectPath};

/// The calls the fake received, in order.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn push(&self, line: impl Into<String>) {
        self.0.lock().unwrap().push(line.into());
    }

    fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

/// The fake manager: it has a default reader, or none.
struct Manager {
    has_reader: bool,
}

#[interface(name = "net.reactivated.Fprint.Manager")]
impl Manager {
    async fn get_default_device(&self) -> fdo::Result<OwnedObjectPath> {
        if self.has_reader {
            Ok(OwnedObjectPath::try_from("/net/reactivated/Fprint/Device/0").unwrap())
        } else {
            Err(fdo::Error::Failed("no devices available".into()))
        }
    }
}

/// The errors of `fprintd` that the fake gives, under `fprintd`'s own error names.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "net.reactivated.Fprint.Error")]
enum FprintError {
    #[zbus(error)]
    ZBus(zbus::Error),
    /// The user has no finger enrolled.
    NoEnrolledPrints(String),
    /// The reader is claimed already.
    AlreadyInUse(String),
}

/// The fake reader: it answers a scan with a script of `VerifyStatus` results.
struct Device {
    log: Log,
    enrolled: Vec<String>,
    script: Vec<(String, bool)>,
    /// The calls the fake never answers, as a reader whose driver hangs.
    hang: Vec<&'static str>,
    /// Whether a verification was started and not yet stopped. Like the real `fprintd`, the fake
    /// counts a scan as in progress until `VerifyStop`, also after a result with `done`, and does
    /// not answer a `Release` before it.
    verifying: Arc<Mutex<bool>>,
    /// Whether the reader is claimed; a `Release` that is not answered leaves it claimed, as the
    /// real `fprintd` did in the hardware test.
    claimed: Arc<Mutex<bool>>,
}

impl Device {
    /// Waits for ever when `call` is one the fake does not answer.
    async fn maybe_hang(&self, call: &str) {
        if self.hang.contains(&call) {
            std::future::pending::<()>().await;
        }
    }
}

#[interface(name = "net.reactivated.Fprint.Device")]
impl Device {
    async fn list_enrolled_fingers(&self, username: String) -> Result<Vec<String>, FprintError> {
        self.log.push(format!("ListEnrolledFingers {username}"));
        self.maybe_hang("ListEnrolledFingers").await;
        if self.enrolled.is_empty() {
            Err(FprintError::NoEnrolledPrints("no prints".into()))
        } else {
            Ok(self.enrolled.clone())
        }
    }

    async fn delete_enrolled_finger(&mut self, finger: String) -> Result<(), FprintError> {
        self.log.push(format!("DeleteEnrolledFinger {finger}"));
        let before = self.enrolled.len();
        self.enrolled.retain(|f| *f != finger);
        if self.enrolled.len() == before {
            Err(FprintError::NoEnrolledPrints("no such print".into()))
        } else {
            Ok(())
        }
    }

    async fn claim(&self, username: String) -> Result<(), FprintError> {
        self.log.push(format!("Claim {username}"));
        self.maybe_hang("Claim").await;
        let mut claimed = self.claimed.lock().unwrap();
        if *claimed {
            return Err(FprintError::AlreadyInUse(
                "Device was already claimed".into(),
            ));
        }
        *claimed = true;
        Ok(())
    }

    async fn release(&self) -> fdo::Result<()> {
        self.log.push("Release");
        self.maybe_hang("Release").await;
        if *self.verifying.lock().unwrap() {
            std::future::pending::<()>().await;
        }
        *self.claimed.lock().unwrap() = false;
        Ok(())
    }

    async fn verify_start(
        &self,
        finger: String,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        self.log.push(format!("VerifyStart {finger}"));
        self.maybe_hang("VerifyStart").await;
        *self.verifying.lock().unwrap() = true;
        for (result, done) in &self.script {
            async_io::Timer::after(Duration::from_millis(20)).await;
            Self::verify_status(&emitter, result.clone(), *done)
                .await
                .map_err(|e| fdo::Error::Failed(e.to_string()))?;
        }
        Ok(())
    }

    async fn verify_stop(&self) -> fdo::Result<()> {
        self.log.push("VerifyStop");
        self.maybe_hang("VerifyStop").await;
        *self.verifying.lock().unwrap() = false;
        Ok(())
    }

    async fn enroll_start(
        &self,
        finger: String,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        self.log.push(format!("EnrollStart {finger}"));
        for (result, done) in &self.script {
            async_io::Timer::after(Duration::from_millis(20)).await;
            Self::enroll_status(&emitter, result.clone(), *done)
                .await
                .map_err(|e| fdo::Error::Failed(e.to_string()))?;
        }
        Ok(())
    }

    async fn enroll_stop(&self) -> fdo::Result<()> {
        self.log.push("EnrollStop");
        Ok(())
    }

    #[zbus(signal)]
    async fn enroll_status(
        emitter: &SignalEmitter<'_>,
        result: String,
        done: bool,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn verify_status(
        emitter: &SignalEmitter<'_>,
        result: String,
        done: bool,
    ) -> zbus::Result<()>;
}

/// How the fake `fprintd` is set up.
struct Setup {
    has_reader: bool,
    enrolled: Vec<&'static str>,
    script: Vec<(&'static str, bool)>,
    hang: Vec<&'static str>,
}

impl Setup {
    /// A reader with one enrolled finger that answers with `script`.
    fn with(script: Vec<(&'static str, bool)>) -> Self {
        Self {
            has_reader: true,
            enrolled: vec!["right-index-finger"],
            script,
            hang: Vec::new(),
        }
    }
}

/// Serves the fake `fprintd` on `daemon` and returns what it needs to stay alive and its log.
async fn fake_fprintd(daemon: &Daemon, setup: Setup) -> (zbus::Connection, Log) {
    let log = Log::default();
    let device = Device {
        log: log.clone(),
        enrolled: setup.enrolled.iter().map(|f| (*f).to_string()).collect(),
        script: setup
            .script
            .iter()
            .map(|(r, d)| ((*r).to_string(), *d))
            .collect(),
        hang: setup.hang,
        verifying: Arc::default(),
        claimed: Arc::default(),
    };
    let connection = Builder::address(daemon.address.as_str())
        .name("net.reactivated.Fprint")
        .serve_at(
            "/net/reactivated/Fprint/Manager",
            Manager {
                has_reader: setup.has_reader,
            },
        )
        .serve_at("/net/reactivated/Fprint/Device/0", device)
        .build()
        .await
        .expect("serve the fake fprintd");
    (connection, log)
}

/// Runs the fingerprint method for `anna` on a thread and returns how it ended.
fn run_method(daemon: &Daemon, cancel: &Cancel) -> MethodEnd {
    let mut method = FingerprintMethod::new("anna").on_bus(daemon.address.clone());
    let cancel = cancel.clone();
    std::thread::spawn(move || method.run(&cancel))
        .join()
        .unwrap()
}

#[test]
fn a_matching_finger_is_a_success() {
    let daemon = Daemon::start();
    run(async {
        let (_fprintd, log) =
            fake_fprintd(&daemon, Setup::with(vec![("verify-match", true)])).await;
        assert_eq!(run_method(&daemon, &Cancel::default()), MethodEnd::Success);
        // The reader is claimed for the user who signs in, scanned, and given back.
        assert_eq!(
            log.lines(),
            [
                "ListEnrolledFingers anna",
                "Claim anna",
                "VerifyStart any",
                "VerifyStop",
                "Release"
            ]
        );
    });
}

#[test]
fn a_finger_that_does_not_match_is_not_recognised() {
    let daemon = Daemon::start();
    run(async {
        let (_fprintd, _log) =
            fake_fprintd(&daemon, Setup::with(vec![("verify-no-match", true)])).await;
        assert_eq!(
            run_method(&daemon, &Cancel::default()),
            MethodEnd::Failure(PromptReason::NotRecognised)
        );
    });
}

#[test]
fn a_retry_result_keeps_the_scan_going() {
    let daemon = Daemon::start();
    run(async {
        let script = vec![
            ("verify-retry-scan", false),
            ("verify-finger-not-centered", false),
            ("verify-match", true),
        ];
        let (_fprintd, _log) = fake_fprintd(&daemon, Setup::with(script)).await;
        assert_eq!(run_method(&daemon, &Cancel::default()), MethodEnd::Success);
    });
}

#[test]
fn a_reader_that_goes_away_is_unavailable() {
    for result in [
        "verify-disconnected",
        "verify-unknown-error",
        "verify-something-new",
    ] {
        let daemon = Daemon::start();
        run(async {
            let (_fprintd, _log) = fake_fprintd(&daemon, Setup::with(vec![(result, true)])).await;
            assert_eq!(
                run_method(&daemon, &Cancel::default()),
                MethodEnd::Unavailable,
                "{result}"
            );
        });
    }
}

/// Waits until the fake has started what `call` starts, then takes it off the bus as a crash does.
async fn die_after(fprintd: zbus::Connection, log: &Log, call: &str) {
    for _ in 0..200 {
        if log.lines().iter().any(|line| line.starts_with(call)) {
            break;
        }
        async_io::Timer::after(Duration::from_millis(20)).await;
    }
    async_io::Timer::after(Duration::from_millis(100)).await;
    fprintd.close().await.unwrap();
}

#[test]
fn an_fprintd_that_dies_during_a_scan_ends_it_as_unavailable() {
    // #770: the scan went on until the whole attempt ran out of time.
    let daemon = Daemon::start();
    run(async {
        let (fprintd, log) = fake_fprintd(&daemon, Setup::with(vec![])).await;
        let cancel = Cancel::default();
        let mut method = FingerprintMethod::new("anna").on_bus(daemon.address.clone());
        let flag = cancel.clone();
        let (sender, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || sender.send(method.run(&flag)));
        die_after(fprintd, &log, "VerifyStart").await;
        let end = ended.recv_timeout(Duration::from_secs(3));
        cancel.cancel();
        assert_eq!(end, Ok(MethodEnd::Unavailable));
    });
}

#[test]
fn a_match_that_comes_just_before_fprintd_dies_counts() {
    let daemon = Daemon::start();
    run(async {
        let (fprintd, log) = fake_fprintd(&daemon, Setup::with(vec![("verify-match", true)])).await;
        let mut method = FingerprintMethod::new("anna").on_bus(daemon.address.clone());
        let handle = std::thread::spawn(move || method.run(&Cancel::default()));
        die_after(fprintd, &log, "VerifyStart").await;
        assert_eq!(handle.join().unwrap(), MethodEnd::Success);
    });
}

#[test]
fn cancelling_stops_the_scan_and_gives_the_reader_back() {
    let daemon = Daemon::start();
    run(async {
        let (_fprintd, log) = fake_fprintd(&daemon, Setup::with(vec![])).await;
        let cancel = Cancel::default();
        let mut method = FingerprintMethod::new("anna").on_bus(daemon.address.clone());
        let flag = cancel.clone();
        let handle = std::thread::spawn(move || method.run(&flag));
        async_io::Timer::after(Duration::from_millis(400)).await;
        cancel.cancel();
        assert_eq!(handle.join().unwrap(), MethodEnd::Cancelled);
        let lines = log.lines();
        assert_eq!(
            &lines[lines.len() - 2..],
            ["VerifyStop", "Release"],
            "{lines:?}"
        );
    });
}

#[test]
fn a_user_with_no_enrolled_finger_is_unavailable() {
    let daemon = Daemon::start();
    run(async {
        let setup = Setup {
            enrolled: vec![],
            ..Setup::with(vec![("verify-match", true)])
        };
        let (_fprintd, log) = fake_fprintd(&daemon, setup).await;
        let method = FingerprintMethod::new("anna").on_bus(daemon.address.clone());
        assert!(!method.available());
        assert_eq!(
            run_method(&daemon, &Cancel::default()),
            MethodEnd::Unavailable
        );
        assert!(
            !log.lines().iter().any(|l| l.starts_with("Claim")),
            "nothing was claimed"
        );
    });
}

#[test]
fn no_reader_and_no_fprintd_are_unavailable() {
    let daemon = Daemon::start();
    run(async {
        // No fprintd on the bus at all.
        let method = FingerprintMethod::new("anna").on_bus(daemon.address.clone());
        assert!(!method.available());
        assert_eq!(
            run_method(&daemon, &Cancel::default()),
            MethodEnd::Unavailable
        );

        // fprintd without a reader.
        let setup = Setup {
            has_reader: false,
            ..Setup::with(vec![])
        };
        let (_fprintd, _log) = fake_fprintd(&daemon, setup).await;
        let _client = connect(&daemon).await;
        assert!(!method.available());
    });
}

#[test]
fn a_reader_with_a_finger_is_available() {
    let daemon = Daemon::start();
    run(async {
        let (_fprintd, _log) = fake_fprintd(&daemon, Setup::with(vec![])).await;
        let method = FingerprintMethod::new("anna").on_bus(daemon.address.clone());
        assert!(method.available());
    });
}

#[test]
fn fingers_are_listed_in_the_closed_order_without_unknown_names() {
    let daemon = Daemon::start();
    run(async {
        let setup = Setup {
            enrolled: vec!["right-index-finger", "a-tentacle", "left-thumb"],
            ..Setup::with(vec![])
        };
        let (_fprintd, log) = fake_fprintd(&daemon, setup).await;
        let fprintd = Fprintd::on_bus(daemon.address.clone());
        assert_eq!(
            fprintd.list("anna").await,
            Ok(vec![
                "left-thumb".to_string(),
                "right-index-finger".to_string()
            ])
        );
        assert_eq!(log.lines(), ["ListEnrolledFingers anna"]);
    });
}

#[test]
fn no_enrolled_finger_is_an_empty_list() {
    let daemon = Daemon::start();
    run(async {
        let setup = Setup {
            enrolled: vec![],
            ..Setup::with(vec![])
        };
        let (_fprintd, _log) = fake_fprintd(&daemon, setup).await;
        let fprintd = Fprintd::on_bus(daemon.address.clone());
        assert_eq!(fprintd.list("anna").await, Ok(vec![]));
    });
}

#[test]
fn deleting_claims_for_the_user_deletes_and_releases() {
    let daemon = Daemon::start();
    run(async {
        let (_fprintd, log) = fake_fprintd(&daemon, Setup::with(vec![])).await;
        let fprintd = Fprintd::on_bus(daemon.address.clone());
        assert_eq!(fprintd.delete("anna", "right-index-finger").await, Ok(()));
        // A finger that is not there is not an error, and the reader is still given back.
        assert_eq!(fprintd.delete("anna", "left-thumb").await, Ok(()));
        assert_eq!(
            log.lines(),
            [
                "Claim anna",
                "DeleteEnrolledFinger right-index-finger",
                "Release",
                "Claim anna",
                "DeleteEnrolledFinger left-thumb",
                "Release"
            ]
        );
    });
}

/// Serves the Agent with the finger calls on `daemon`, where uid `n` has the account `user<n>`. Without the PIN
/// service, so no call that asks for a PIN starts.
async fn agent_with_fingerprints(daemon: &Daemon) -> zbus::Connection {
    agent_with(daemon, None, Extras::default()).await
}

/// As [`agent_with_fingerprints`], with `extras` besides and the users' files in `dir`.
async fn agent_with(daemon: &Daemon, dir: Option<&Path>, extras: Extras) -> zbus::Connection {
    serve_with_extras(
        Builder::address(daemon.address.as_str()),
        Config::new(vec![]),
        dir.map(|dir| UserPolicyStore::new(dir.join("users"))),
        Extras {
            fingerprints: Some(Fingerprints {
                fprintd: Fprintd::on_bus(daemon.address.clone()),
                username_of: Arc::new(|uid| Some(format!("user{uid}"))),
                verifier: Arc::new(NoPin),
            }),
            ..extras
        },
    )
    .await
    .expect("serve the Agent")
}

#[test]
fn a_caller_lists_and_deletes_only_its_own_fingers() {
    let daemon = Daemon::start();
    run(async {
        let (_fprintd, log) = fake_fprintd(&daemon, Setup::with(vec![])).await;
        let dir = private_dir();
        let (extras, socket) = pin_extras(dir.path());
        let _agent = agent_with(&daemon, Some(dir.path()), extras).await;
        let client = connect(&daemon).await;
        let me = format!("user{}", my_uid());
        let reply = call(&client, "ListFingerprints", &())
            .await
            .expect("the list");
        let fingers: Vec<String> = reply.body().deserialize().unwrap();
        assert_eq!(fingers, ["right-index-finger"]);
        assert_eq!(
            delete(&client, &socket, "right-index-finger", b"1234").await,
            "success"
        );
        // There is no argument that names a user: fprintd is only ever asked for the caller.
        assert_eq!(
            log.lines(),
            [
                format!("ListEnrolledFingers {me}"),
                format!("Claim {me}"),
                "DeleteEnrolledFinger right-index-finger".to_string(),
                "Release".to_string()
            ]
        );
    });
}

/// R-20, #362: a finger call that waits on a slow `fprintd` holds up nobody else's call. Another
/// connection opens a prompt, which changes the Agent's state, while `ListFingerprints` waits.
#[test]
fn a_slow_fprintd_does_not_hold_up_other_calls() {
    let daemon = Daemon::start();
    run(async {
        let mut setup = Setup::with(vec![]);
        setup.hang = vec!["ListEnrolledFingers"];
        let (_fprintd, _log) = fake_fprintd(&daemon, setup).await;
        let _agent = agent_with_fingerprints(&daemon).await;
        let (lister, opener) = (connect(&daemon).await, connect(&daemon).await);
        let list = call(&lister, "ListFingerprints", &());
        let other = async {
            // Let the list call reach the fake and wait there.
            async_io::Timer::after(Duration::from_millis(300)).await;
            let started = std::time::Instant::now();
            call(
                &opener,
                "OpenPrompt",
                &(pid("p1").as_str(), i64::from(my_uid())),
            )
            .await
            .expect("open the prompt");
            started.elapsed()
        };
        let (listed, took) = futures_lite::future::zip(list, other).await;
        assert!(
            took < Duration::from_secs(1),
            "OpenPrompt waited {took:?} for the finger call"
        );
        // The finger call itself ends at its own limit, as unavailable.
        assert!(
            is_error(&listed, "io.github.LinuxHello.Error.Unavailable"),
            "{listed:?}"
        );
    });
}

#[test]
fn an_unknown_finger_name_is_invalid() {
    let daemon = Daemon::start();
    run(async {
        let (_fprintd, log) = fake_fprintd(&daemon, Setup::with(vec![])).await;
        let _agent = agent_with_fingerprints(&daemon).await;
        let client = connect(&daemon).await;
        for finger in ["any", "", "right-index-finger ", "../anna"] {
            let result = call(&client, "DeleteFingerprint", &("p", finger)).await;
            assert!(
                is_error(&result, "io.github.LinuxHello.Error.InvalidArgument"),
                "{finger:?}: {result:?}"
            );
        }
        assert!(log.lines().is_empty(), "fprintd was not asked");
    });
}

#[test]
fn the_finger_calls_without_fprintd_are_unavailable() {
    let daemon = Daemon::start();
    run(async {
        let dir = private_dir();
        let (extras, socket) = pin_extras(dir.path());
        let _agent = agent_with(&daemon, Some(dir.path()), extras).await;
        let client = connect(&daemon).await;
        let listed = call(&client, "ListFingerprints", &()).await;
        assert!(
            is_error(&listed, "io.github.LinuxHello.Error.Unavailable"),
            "{listed:?}"
        );
        assert_eq!(
            delete(&client, &socket, "left-thumb", b"1234").await,
            "failure"
        );
    });
}

/// Calls `DeleteFingerprint` on a new prompt, sends `pin` and returns the word of the `Result`.
async fn delete(client: &zbus::Connection, socket: &Path, finger: &str, pin: &[u8]) -> String {
    let id = pid(&format!("delete-{finger}-{}", String::from_utf8_lossy(pin)));
    call(client, "OpenPrompt", &(id.as_str(), i64::from(my_uid())))
        .await
        .expect("open");
    call(client, "Subscribe", &(id.as_str(),))
        .await
        .expect("subscribe");
    let mut results = signals(client, "Result").await;
    call(client, "DeleteFingerprint", &(id.as_str(), finger))
        .await
        .expect("the call starts");
    call(client, "ExpectPin", &(id.as_str(),))
        .await
        .expect("expect a PIN");
    send_pin(socket, pin);
    let signal = next_within(&mut results, 5_000).await.expect("a Result");
    let (_p, result, _r, _s): (String, String, String, u32) = signal.body().deserialize().unwrap();
    call(client, "ClosePrompt", &(id.as_str(),))
        .await
        .expect("close");
    result
}

#[test]
fn deleting_a_finger_asks_for_the_pin_first() {
    let daemon = Daemon::start();
    run(async {
        let (_fprintd, log) = fake_fprintd(&daemon, Setup::with(vec![])).await;
        let dir = private_dir();
        let (extras, _socket) = pin_extras(dir.path());
        let _agent = agent_with(&daemon, Some(dir.path()), extras).await;
        let client = connect(&daemon).await;
        let id = pid("delete");
        call(&client, "OpenPrompt", &(id.as_str(), i64::from(my_uid())))
            .await
            .expect("open");
        call(&client, "Subscribe", &(id.as_str(),))
            .await
            .expect("subscribe");
        let mut results = signals(&client, "Result").await;
        call(
            &client,
            "DeleteFingerprint",
            &(id.as_str(), "right-index-finger"),
        )
        .await
        .expect("the call starts");
        assert!(next_within(&mut results, 300).await.is_none(), "it waits");
        // The form of an older settings page, without a prompt, deletes nothing.
        let old = call(&client, "DeleteFingerprint", &("right-index-finger",)).await;
        assert!(old.is_err(), "{old:?}");
        assert!(log.lines().is_empty(), "{:?}", log.lines());
    });
}

#[test]
fn a_wrong_pin_deletes_nothing_and_counts() {
    let daemon = Daemon::start();
    run(async {
        let (_fprintd, log) = fake_fprintd(&daemon, Setup::with(vec![])).await;
        let dir = private_dir();
        let (extras, socket) = pin_extras(dir.path());
        let _agent = agent_with(&daemon, Some(dir.path()), extras).await;
        let client = connect(&daemon).await;
        // Three wrong PINs lock the PIN here, and then the right one deletes nothing either.
        for (pin, result) in [
            (b"0000", "failure"),
            (b"0001", "failure"),
            (b"0002", "locked-out"),
            (b"1234", "locked-out"),
        ] {
            assert_eq!(
                delete(&client, &socket, "right-index-finger", pin).await,
                result
            );
        }
        assert!(log.lines().is_empty(), "{:?}", log.lines());
    });
}

/// A verifier for which no PIN is right.
struct NoPin;

impl PinVerifier for NoPin {
    fn available(&self, _uid: u32) -> bool {
        false
    }
    fn verify(&self, _uid: u32, _pin: &[u8]) -> Result<bool, VerifyError> {
        Err(VerifyError)
    }
}

/// Enrols `right-index-finger` of `anna` against a fake that answers with `script`, and returns
/// the outcome, the steps and the fake's log.
fn enrol_with(
    script: Vec<(&'static str, bool)>,
) -> (
    PromptResult,
    PromptReason,
    Vec<(EnrolStep, u32)>,
    Vec<String>,
) {
    let daemon = Daemon::start();
    run(async {
        let (_fprintd, log) = fake_fprintd(&daemon, Setup::with(script)).await;
        let fprintd = Fprintd::on_bus(daemon.address.clone());
        let mut steps = Vec::new();
        let outcome = fprintd
            .enrol(
                "anna",
                "right-index-finger",
                &Cancel::default(),
                &mut |step, done| {
                    steps.push((step, done));
                },
            )
            .await;
        (outcome.result, outcome.reason, steps, log.lines())
    })
}

#[test]
fn enrolment_reports_each_touch() {
    let (result, _, steps, log) = enrol_with(vec![
        ("enroll-stage-passed", false),
        ("enroll-retry-scan", false),
        ("enroll-finger-not-centered", false),
        ("enroll-swipe-too-short", false),
        ("enroll-remove-and-retry", false),
        ("enroll-stage-passed", false),
        ("enroll-completed", true),
    ]);
    assert_eq!(result, PromptResult::Success);
    assert_eq!(
        steps,
        [
            (EnrolStep::Waiting, 0),
            (EnrolStep::Passed, 1),
            (EnrolStep::Waiting, 1),
            (EnrolStep::Retry, 1),
            (EnrolStep::NotCentred, 1),
            (EnrolStep::TooShort, 1),
            (EnrolStep::Lift, 1),
            (EnrolStep::Passed, 2),
            (EnrolStep::Waiting, 2),
        ]
    );
    // Claimed for the user, enrolled, and always stopped and given back.
    assert_eq!(
        log,
        [
            "Claim anna",
            "EnrollStart right-index-finger",
            "EnrollStop",
            "Release"
        ]
    );
}

#[test]
fn an_fprintd_that_dies_during_an_enrolment_ends_it_as_device_gone() {
    let daemon = Daemon::start();
    run(async {
        let (fake, log) = fake_fprintd(&daemon, Setup::with(vec![])).await;
        let fprintd = Fprintd::on_bus(daemon.address.clone());
        let cancel = Cancel::default();
        let flag = cancel.clone();
        let (sender, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let outcome = futures_lite::future::block_on(fprintd.enrol(
                "anna",
                "right-index-finger",
                &flag,
                &mut |_, _| {},
            ));
            sender.send((outcome.result, outcome.reason))
        });
        die_after(fake, &log, "EnrollStart").await;
        let end = ended.recv_timeout(Duration::from_secs(3));
        cancel.cancel();
        assert_eq!(end, Ok((PromptResult::Failure, PromptReason::DeviceGone)));
    });
}

#[test]
fn an_enrolment_that_fails_says_why() {
    for (status, reason) in [
        ("enroll-duplicate", PromptReason::Duplicate),
        ("enroll-data-full", PromptReason::StorageFull),
        ("enroll-disconnected", PromptReason::DeviceGone),
        ("enroll-failed", PromptReason::None),
        ("enroll-unknown-error", PromptReason::None),
    ] {
        let (result, why, _, log) = enrol_with(vec![(status, true)]);
        assert_eq!((result, why), (PromptResult::Failure, reason), "{status}");
        assert_eq!(&log[log.len() - 2..], ["EnrollStop", "Release"], "{status}");
    }
}

#[test]
fn enrolment_without_a_pin_set_is_refused_before_fprintd_is_asked() {
    let daemon = Daemon::start();
    run(async {
        let (_fprintd, log) = fake_fprintd(&daemon, Setup::with(vec![])).await;
        let _agent = agent_with_fingerprints(&daemon).await;
        let client = connect(&daemon).await;
        // No prompt, and no PIN service: refused, and fprintd is never asked.
        let result = call(&client, "EnrolFingerprint", &("p", "right-index-finger")).await;
        assert!(result.is_err(), "{result:?}");
        let unknown = call(&client, "EnrolFingerprint", &("p", "any")).await;
        assert!(
            is_error(&unknown, "io.github.LinuxHello.Error.InvalidArgument"),
            "{unknown:?}"
        );
        assert!(
            log.lines().is_empty(),
            "fprintd was not asked: {:?}",
            log.lines()
        );
    });
}

/// Cancels a scan of a fake whose `hang` calls never answer, and returns how long the method took
/// to end after the cancel and the calls the fake saw.
fn cancel_with_hanging(hang: Vec<&'static str>) -> (Duration, MethodEnd, Vec<String>) {
    let daemon = Daemon::start();
    run(async {
        let setup = Setup {
            hang,
            ..Setup::with(vec![])
        };
        let (_fprintd, log) = fake_fprintd(&daemon, setup).await;
        let cancel = Cancel::default();
        let mut method = FingerprintMethod::new("anna").on_bus(daemon.address.clone());
        let flag = cancel.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(method.run(&flag));
        });
        async_io::Timer::after(Duration::from_millis(400)).await;
        cancel.cancel();
        let cancelled = std::time::Instant::now();
        let end = receiver
            .recv_timeout(Duration::from_secs(30))
            .expect("the method ended within 30 s of the cancel");
        (cancelled.elapsed(), end, log.lines())
    })
}

#[test]
fn a_cancelled_scan_ends_when_fprintd_does_not_answer_verify_stop() {
    let (took, end, lines) = cancel_with_hanging(vec!["VerifyStop"]);
    assert_eq!(end, MethodEnd::Cancelled, "{lines:?}");
    assert!(took < Duration::from_secs(12), "took {took:?}");
    assert!(lines.contains(&"Release".to_string()), "{lines:?}");
}

#[test]
fn a_cancelled_scan_ends_when_fprintd_does_not_answer_verify_start() {
    let (took, end, lines) = cancel_with_hanging(vec!["VerifyStart"]);
    assert_ne!(end, MethodEnd::Success, "{lines:?}");
    assert!(took < Duration::from_secs(12), "took {took:?}");
}

#[test]
fn a_cancelled_scan_ends_when_fprintd_answers_nothing_after_the_claim() {
    let (took, _end, lines) = cancel_with_hanging(vec!["VerifyStart", "VerifyStop", "Release"]);
    assert!(took < Duration::from_secs(17), "took {took:?} {lines:?}");
}

#[test]
fn a_touch_is_asked_for_only_once_the_reader_scans() {
    let daemon = Daemon::start();
    run(async {
        let (_fprintd, log) =
            fake_fprintd(&daemon, Setup::with(vec![("verify-match", true)])).await;
        let mut method = FingerprintMethod::new("anna").on_bus(daemon.address.clone());
        // On a thread of its own, as in `run_method`. What `fprintd` had been told when it was ready:
        let (end, seen) = std::thread::spawn(move || {
            let seen = std::cell::RefCell::new(Vec::new());
            let ready = || seen.borrow_mut().push(log.lines());
            let end = method.run_ready(&Cancel::default(), &ready);
            (end, seen.into_inner())
        })
        .join()
        .unwrap();
        assert_eq!(end, MethodEnd::Success);
        assert_eq!(seen.len(), 1, "said once");
        assert!(
            seen[0].iter().any(|line| line.starts_with("VerifyStart")),
            "{seen:?}"
        );
    });
}

#[test]
fn a_finished_scan_is_stopped_before_the_reader_is_given_back() {
    for result in ["verify-match", "verify-no-match", "verify-disconnected"] {
        let daemon = Daemon::start();
        run(async {
            let (_fprintd, log) = fake_fprintd(&daemon, Setup::with(vec![(result, true)])).await;
            let started = std::time::Instant::now();
            run_method(&daemon, &Cancel::default());
            // A Release that fprintd does not answer would take the five seconds of the call limit.
            assert!(
                started.elapsed() < Duration::from_secs(4),
                "{result}: {:?}",
                started.elapsed()
            );
            let lines = log.lines();
            assert_eq!(
                &lines[lines.len() - 2..],
                ["VerifyStop", "Release"],
                "{result}: {lines:?}"
            );
        });
    }
}

#[test]
fn the_reader_can_be_claimed_again_after_a_scan_that_did_not_match() {
    let daemon = Daemon::start();
    run(async {
        let (_fprintd, log) =
            fake_fprintd(&daemon, Setup::with(vec![("verify-no-match", true)])).await;
        for _ in 0..2 {
            assert_eq!(
                run_method(&daemon, &Cancel::default()),
                MethodEnd::Failure(PromptReason::NotRecognised)
            );
        }
        let claims = log.lines().iter().filter(|l| *l == "Claim anna").count();
        assert_eq!(claims, 2, "{:?}", log.lines());
    });
}

/// A wrong PIN at `sudo` starts the next attempt while the cancelled scan of the last one still holds
/// the reader. The finger must work in that next attempt too.
#[test]
fn a_reader_that_is_just_being_given_back_is_waited_for() {
    let daemon = Daemon::start();
    run(async {
        let (fprintd, log) = fake_fprintd(&daemon, Setup::with(vec![("verify-match", true)])).await;
        let claimed = claimed_reader(&fprintd).await;
        let giving_back = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            *claimed.lock().unwrap() = false;
        });
        assert_eq!(run_method(&daemon, &Cancel::default()), MethodEnd::Success);
        giving_back.join().unwrap();
        assert!(
            log.lines().contains(&"Release".to_string()),
            "{:?}",
            log.lines()
        );
    });
}

/// Another program may keep the reader: the attempt then goes on without the finger.
#[test]
fn a_reader_that_stays_in_use_is_unavailable() {
    let daemon = Daemon::start();
    run(async {
        let (fprintd, log) = fake_fprintd(&daemon, Setup::with(vec![("verify-match", true)])).await;
        let _claimed = claimed_reader(&fprintd).await;
        let start = Instant::now();
        assert_eq!(
            run_method(&daemon, &Cancel::default()),
            MethodEnd::Unavailable
        );
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{:?}",
            start.elapsed()
        );
        assert!(
            !log.lines()
                .iter()
                .any(|l| l == "Release" || l.starts_with("VerifyStart")),
            "the reader belongs to somebody else: {:?}",
            log.lines()
        );
    });
}

/// Waiting for the reader ends at once when the attempt is cancelled.
#[test]
fn waiting_for_a_reader_in_use_can_be_cancelled() {
    let daemon = Daemon::start();
    run(async {
        let (fprintd, _log) =
            fake_fprintd(&daemon, Setup::with(vec![("verify-match", true)])).await;
        let _claimed = claimed_reader(&fprintd).await;
        let cancel = Cancel::default();
        cancel.cancel();
        let start = Instant::now();
        assert_eq!(run_method(&daemon, &cancel), MethodEnd::Cancelled);
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "{:?}",
            start.elapsed()
        );
    });
}

/// Marks the fake reader as claimed by somebody else and returns the mark.
async fn claimed_reader(fprintd: &zbus::Connection) -> Arc<Mutex<bool>> {
    let device = fprintd
        .object_server()
        .interface::<_, Device>("/net/reactivated/Fprint/Device/0")
        .await
        .unwrap();
    let claimed = device.get().await.claimed.clone();
    *claimed.lock().unwrap() = true;
    claimed
}

/// A prompt of the caller's own, open and subscribed to.
async fn open_prompt(client: &zbus::Connection, name: &str) -> String {
    let id = pid(name).to_string();
    call(client, "OpenPrompt", &(id.as_str(), i64::from(my_uid())))
        .await
        .expect("open");
    call(client, "Subscribe", &(id.as_str(),))
        .await
        .expect("subscribe");
    id
}

/// Calls `member` on the prompt `id`, sends `pin` when there is one, and returns the word and the reason of
/// the `Result`; `None` when nothing ends within half a second, because the Agent waits for a PIN.
async fn change(
    client: &zbus::Connection,
    socket: &Path,
    id: &str,
    (member, finger): (&str, Option<&str>),
    pin: Option<&[u8]>,
) -> Option<(String, String)> {
    let mut results = signals(client, "Result").await;
    match finger {
        Some(finger) => call(client, member, &(id, finger)).await,
        None => call(client, member, &(id,)).await,
    }
    .expect("the call starts");
    if let Some(pin) = pin {
        call(client, "ExpectPin", &(id,))
            .await
            .expect("expect a PIN");
        send_pin(socket, pin);
    }
    let signal = next_within(&mut results, 1_000).await?;
    let (_p, result, reason, _s): (String, String, String, u32) =
        signal.body().deserialize().unwrap();
    Some((result, reason))
}

/// Runs `test` with an Agent whose `fprintd` has two fingers and answers a touch with `script`, a client and
/// the locks the Agent counts.
fn in_a_round(
    script: Vec<(&'static str, bool)>,
    test: impl AsyncFnOnce(zbus::Connection, std::path::PathBuf, Arc<Locks>, Log, String),
) {
    let daemon = Daemon::start();
    run(async {
        let mut setup = Setup::with(script);
        setup.enrolled.push("left-thumb");
        let (_fprintd, log) = fake_fprintd(&daemon, setup).await;
        let dir = private_dir();
        let (extras, socket) = pin_extras(dir.path());
        let locks = Arc::new(Locks::default());
        let extras = Extras {
            locks: Some(Arc::clone(&locks)),
            ..extras
        };
        let _agent = agent_with(&daemon, Some(dir.path()), extras).await;
        let client = connect(&daemon).await;
        test(client, socket, locks, log, daemon.address.clone()).await;
    });
}

const DELETE_THUMB: (&str, Option<&str>) = ("DeleteFingerprint", Some("left-thumb"));
const DELETE_INDEX: (&str, Option<&str>) = ("DeleteFingerprint", Some("right-index-finger"));
const OPEN: (&str, Option<&str>) = ("OpenEnrolment", None);

/// The word and no reason.
fn word(result: &str) -> Option<(String, String)> {
    Some((result.to_string(), String::new()))
}

#[test]
fn in_an_open_round_no_change_asks_for_the_pin() {
    let touches = vec![("enroll-stage-passed", false), ("enroll-completed", true)];
    in_a_round(touches, async |client, socket, _locks, log, _| {
        let id = open_prompt(&client, "round").await;
        let opened = change(&client, &socket, &id, OPEN, Some(b"1234")).await;
        assert_eq!(opened, word("success"));
        for finger in [DELETE_THUMB, DELETE_INDEX] {
            assert_eq!(
                change(&client, &socket, &id, finger, None).await,
                word("success")
            );
        }
        let record = ("EnrolFingerprint", Some("left-thumb"));
        assert_eq!(
            change(&client, &socket, &id, record, None).await,
            word("success")
        );
        let lines = log.lines();
        assert!(lines.contains(&"DeleteEnrolledFinger left-thumb".to_string()));
        assert!(lines.contains(&"EnrollStart left-thumb".to_string()));
    });
}

#[test]
fn a_round_opens_only_after_the_pin() {
    in_a_round(vec![], async |client, socket, _locks, log, _| {
        let id = open_prompt(&client, "round").await;
        // No PIN yet, then a wrong one.
        assert_eq!(change(&client, &socket, &id, OPEN, None).await, None);
        call(&client, "ClosePrompt", &(id.as_str(),)).await.unwrap();
        let id = open_prompt(&client, "round-2").await;
        let wrong = change(&client, &socket, &id, OPEN, Some(b"0000")).await;
        assert_eq!(wrong.unwrap().0, "failure");
        assert_eq!(
            change(&client, &socket, &id, DELETE_THUMB, None).await,
            None
        );
        assert!(log.lines().is_empty(), "{:?}", log.lines());
    });
}

#[test]
fn a_round_is_only_for_the_prompt_that_opened_it() {
    in_a_round(vec![], async |client, socket, _locks, log, address| {
        let id = open_prompt(&client, "round").await;
        change(&client, &socket, &id, OPEN, Some(b"1234")).await;
        // Another prompt of the same program asks for the PIN.
        let other = open_prompt(&client, "other").await;
        assert_eq!(
            change(&client, &socket, &other, DELETE_THUMB, None).await,
            None
        );
        // Another program of the same person cannot use the prompt of the round.
        let stranger = Builder::address(address.as_str()).build().await.unwrap();
        let refused = call(&stranger, "DeleteFingerprint", &(id.as_str(), "left-thumb")).await;
        assert!(
            is_error(&refused, "io.github.LinuxHello.Error.Denied"),
            "{refused:?}"
        );
        assert!(log.lines().is_empty(), "{:?}", log.lines());
    });
}

#[test]
fn a_round_closes_at_a_lock_and_with_its_prompt() {
    in_a_round(vec![], async |client, socket, locks, log, _| {
        let id = open_prompt(&client, "round").await;
        change(&client, &socket, &id, OPEN, Some(b"1234")).await;
        locks.note();
        // The page sends no PIN in a round, so it hears at once that the round is over.
        let late = call(&client, "DeleteFingerprint", &(id.as_str(), "left-thumb")).await;
        assert!(
            is_error(&late, "io.github.LinuxHello.Error.Denied"),
            "{late:?}"
        );
        // One more PIN on the same prompt opens the next round.
        let again = change(&client, &socket, &id, OPEN, Some(b"1234")).await;
        assert_eq!(again, word("success"));
        assert!(log.lines().is_empty(), "{:?}", log.lines());
        // A prompt of the same id that is opened again starts without a round.
        let id = open_prompt(&client, "round-2").await;
        change(&client, &socket, &id, OPEN, Some(b"1234")).await;
        call(&client, "ClosePrompt", &(id.as_str(),)).await.unwrap();
        let id = open_prompt(&client, "round-2").await;
        assert_eq!(
            change(&client, &socket, &id, DELETE_THUMB, None).await,
            None
        );
        assert!(log.lines().is_empty(), "{:?}", log.lines());
    });
}

#[test]
fn a_round_does_not_stand_in_for_the_pin_of_another_call() {
    in_a_round(vec![], async |client, socket, _locks, _log, _| {
        let id = open_prompt(&client, "round").await;
        change(&client, &socket, &id, OPEN, Some(b"1234")).await;
        let policy = (
            "SetUserPolicy",
            Some("[methods]\nbiometrics_allowed = false\n"),
        );
        assert_eq!(change(&client, &socket, &id, policy, None).await, None);
    });
}

#[test]
fn a_finger_test_signs_nobody_in() {
    for (script, end) in [
        (vec![("verify-match", true)], ("success", "")),
        (
            vec![("verify-no-match", true)],
            ("failure", "not-recognised"),
        ),
    ] {
        in_a_round(script, async |client, socket, _locks, log, address| {
            // It needs no PIN, and it opens no round.
            let id = open_prompt(&client, "test").await;
            let test = ("TestFingerprint", None);
            let ended = change(&client, &socket, &id, test, None).await;
            assert_eq!(ended, Some((end.0.to_string(), end.1.to_string())));
            assert_eq!(
                change(&client, &socket, &id, DELETE_THUMB, None).await,
                None
            );
            let lines = log.lines();
            assert!(lines.contains(&"VerifyStart any".to_string()));
            assert!(lines.contains(&"Release".to_string()), "{lines:?}");
            assert!(!lines.iter().any(|line| line.starts_with("Delete")));
            // Nobody else can start one on this prompt.
            let stranger = Builder::address(address.as_str()).build().await.unwrap();
            let refused = call(&stranger, "TestFingerprint", &(id.as_str(),)).await;
            assert!(
                is_error(&refused, "io.github.LinuxHello.Error.Denied"),
                "{refused:?}"
            );
        });
    }
}

/// Notes when the prompt window is started and stopped.
#[derive(Clone, Default)]
struct WindowLog(Arc<Mutex<Vec<&'static str>>>);

impl WindowUnit for WindowLog {
    fn start(&self, _uid: u32) -> bool {
        self.0.lock().unwrap().push("start");
        true
    }
    fn stop(&self, _uid: u32) {
        self.0.lock().unwrap().push("stop");
    }
}

/// Keeps what the Agent audits.
#[derive(Clone, Default)]
struct Audited(Arc<Mutex<Vec<Event>>>);

impl AuditSink for Audited {
    fn record(&self, event: &Event) {
        self.0.lock().unwrap().push(event.clone());
    }
}

impl Audited {
    /// How many refused requests were recorded.
    fn refusals(&self) -> usize {
        let events = self.0.lock().unwrap();
        events
            .iter()
            .filter(|event| format!("{event:?}").contains("kind: Denied"))
            .count()
    }
}

/// A page, the prompt window, the PIN socket, what the fingerprint service was asked, what the window did and
/// what was audited.
struct Asking {
    page: zbus::Connection,
    window: zbus::Connection,
    socket: std::path::PathBuf,
    log: Log,
    shown: WindowLog,
    audited: Audited,
}

impl Asking {
    /// The question the window is told, once it is told one that is not number `old`.
    async fn question(&self, old: Option<u64>) -> (u64, String) {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(reply) = call(&self.window, "GetPinRequest", &()).await {
                let (request, reason): (u64, String) = reply.body().deserialize().unwrap();
                if Some(request) != old {
                    return (request, reason);
                }
            }
            assert!(Instant::now() < until, "the window was never told");
            async_io::Timer::after(Duration::from_millis(5)).await;
        }
    }

    /// The person types `pin` in the window for question `request`.
    async fn types(&self, request: u64, pin: &[u8]) {
        call(&self.window, "ExpectRequestedPin", &(request,))
            .await
            .expect("announced");
        send_pin(&self.socket, pin);
    }
}

/// Runs `test` with an Agent that takes one connection for its prompt window.
fn asking(test: impl AsyncFnOnce(Asking)) {
    let daemon = Daemon::start();
    run(async {
        let mut setup = Setup::with(vec![]);
        setup.enrolled.push("left-thumb");
        let (_fprintd, log) = fake_fprintd(&daemon, setup).await;
        let dir = private_dir();
        let (extras, socket) = pin_extras(dir.path());
        let (page, window) = (connect(&daemon).await, connect(&daemon).await);
        let own = window.unique_name().unwrap().to_string();
        let shown = WindowLog::default();
        let audited = Audited::default();
        let extras = Extras {
            audit: Some(Audit::new(Box::new(audited.clone()))),
            prompt_window: Some(PromptWindow {
                desk: Arc::default(),
                check: Arc::new(move |_, caller, waiting| {
                    let is_window = caller.as_str() == own && waiting.contains(&my_uid());
                    Box::pin(async move {
                        if is_window {
                            PromptPeer::Pinned
                        } else {
                            PromptPeer::Refused
                        }
                    })
                }),
                unit: Arc::new(shown.clone()),
            }),
            ..extras
        };
        let _agent = agent_with(&daemon, Some(dir.path()), extras).await;
        test(Asking {
            page,
            window,
            socket,
            log,
            shown,
            audited,
        })
        .await;
    });
}

const DENIED: &str = "io.github.LinuxHello.Error.Denied";
const INVALID: &str = "io.github.LinuxHello.Error.InvalidArgument";
const BUSY: &str = "io.github.LinuxHello.Error.LimitReached";

#[test]
fn a_pin_from_the_window_lets_the_change_of_the_page_happen() {
    asking(async |on| {
        let id = open_prompt(&on.page, "ask").await;
        let mut results = signals(&on.page, "Result").await;
        call(&on.page, "DeleteFingerprint", &(id.as_str(), "left-thumb"))
            .await
            .unwrap();
        call(&on.page, "AskForPin", &(id.as_str(),)).await.unwrap();
        let (first, reason) = on.question(None).await;
        assert_eq!(reason, "finger-delete");
        // A wrong PIN is not the end: the window hears a new number, and the page hears nothing.
        on.types(first, b"0000").await;
        let (second, reason) = on.question(Some(first)).await;
        assert_eq!(reason, "finger-delete");
        assert!(on.log.lines().is_empty(), "{:?}", on.log.lines());
        assert!(is_error(
            &call(&on.window, "ExpectRequestedPin", &(first,)).await,
            DENIED
        ));
        on.types(second, b"1234").await;
        let signal = next_within(&mut results, 5_000).await.expect("a result");
        let (_p, result, _r, _s): (String, String, String, u32) =
            signal.body().deserialize().unwrap();
        assert_eq!(result, "success");
        let lines = on.log.lines();
        assert!(lines.contains(&"DeleteEnrolledFinger left-thumb".to_string()));
        assert_eq!(*on.shown.0.lock().unwrap(), ["start", "stop"]);
        assert!(is_error(
            &call(&on.window, "GetPinRequest", &()).await,
            DENIED
        ));
    });
}

#[test]
fn each_wrong_pin_in_the_window_is_audited() {
    asking(async |on| {
        let id = open_prompt(&on.page, "ask").await;
        let mut results = signals(&on.page, "Result").await;
        call(&on.page, "DeleteFingerprint", &(id.as_str(), "left-thumb"))
            .await
            .unwrap();
        call(&on.page, "AskForPin", &(id.as_str(),)).await.unwrap();
        let (first, _) = on.question(None).await;
        on.types(first, b"907351").await;
        let (second, _) = on.question(Some(first)).await;
        on.types(second, b"860249").await;
        let (third, _) = on.question(Some(second)).await;
        on.types(third, b"1234").await;
        next_within(&mut results, 5_000).await.expect("a result");
        let events = on.audited.0.lock().unwrap();
        let records: Vec<_> = events.iter().map(Event::fields).collect();
        let word = |record: &[(&str, String)], name: &str| {
            let field = record.iter().find(|(n, _)| *n == name);
            field.map(|(_, value)| value.clone()).unwrap_or_default()
        };
        let said: Vec<_> = records
            .iter()
            .map(|r| ["LH_EVENT", "LH_REASON", "LH_OUTCOME"].map(|name| word(r, name)))
            .collect();
        let wrong = ["wrong_pin", "finger_deletion", "refused"].map(String::from);
        let done = ["finger_deletion", "", "success"].map(String::from);
        assert_eq!(said, [wrong.clone(), wrong, done]);
        for record in &records {
            assert_eq!(word(record, "LH_UID"), my_uid().to_string());
            for typed in ["907351", "860249", "1234"] {
                // The id of a kind of record is a fixed number and may hold any digits.
                assert!(!record
                    .iter()
                    .any(|(name, value)| *name != "MESSAGE_ID" && value.contains(typed)));
            }
        }
    });
}

#[test]
fn a_page_asks_and_only_the_window_gets_the_question() {
    asking(async |on| {
        let id = open_prompt(&on.page, "ask").await;
        let mut results = signals(&on.page, "Result").await;
        call(&on.page, "OpenEnrolment", &(id.as_str(),))
            .await
            .unwrap();
        // Nobody asked yet, so the window is told nothing either.
        for client in [&on.page, &on.window] {
            assert!(is_error(&call(client, "GetPinRequest", &()).await, DENIED));
        }
        call(&on.page, "AskForPin", &(id.as_str(),)).await.unwrap();
        let (request, _) = on.question(None).await;
        // The page that asked is refused like any other program.
        for refused in [
            call(&on.page, "GetPinRequest", &()).await,
            call(&on.page, "ExpectRequestedPin", &(request,)).await,
            call(&on.page, "RefusePinRequest", &(request,)).await,
            // It is no passkey request.
            call(&on.window, "GetPasskeyRequest", &()).await,
            call(&on.window, "ExpectPasskeyPin", &(request,)).await,
        ] {
            assert!(is_error(&refused, DENIED), "{refused:?}");
        }
        // One question at a time.
        assert!(is_error(
            &call(&on.page, "AskForPin", &(id.as_str(),)).await,
            BUSY
        ));
        // The person refuses, and nothing is opened.
        call(&on.window, "RefusePinRequest", &(request,))
            .await
            .expect("refused");
        let signal = next_within(&mut results, 5_000).await.expect("a result");
        let (_p, result, _r, _s): (String, String, String, u32) =
            signal.body().deserialize().unwrap();
        assert_eq!(result, "cancelled");
        assert_eq!(
            change(&on.page, &on.socket, &id, DELETE_THUMB, None).await,
            None,
            "no round is open"
        );
    });
}

#[test]
fn the_windows_own_first_look_is_not_audited_as_a_refusal() {
    asking(async |on| {
        let id = open_prompt(&on.page, "ask").await;
        let mut results = signals(&on.page, "Result").await;
        call(&on.page, "OpenEnrolment", &(id.as_str(),))
            .await
            .unwrap();
        call(&on.page, "AskForPin", &(id.as_str(),)).await.unwrap();
        // The window looks for a passkey request first. None waits, but its own question does.
        let look = async |client| call(client, "GetPasskeyRequest", &()).await;
        assert!(is_error(&look(&on.window).await, DENIED));
        assert_eq!(on.audited.refusals(), 0);
        // Any other program that looks is recorded, with the same answer.
        assert!(is_error(&look(&on.page).await, DENIED));
        assert_eq!(on.audited.refusals(), 1);
        // So is the window, once its question has ended.
        let (request, _) = on.question(None).await;
        call(&on.window, "RefusePinRequest", &(request,))
            .await
            .expect("refused");
        next_within(&mut results, 5_000).await.expect("a result");
        assert!(is_error(&look(&on.window).await, DENIED));
        assert_eq!(on.audited.refusals(), 2);
    });
}

#[test]
fn the_window_is_told_the_reason_by_the_agent() {
    asking(async |on| {
        for (n, (member, finger, reason)) in [
            ("EnrolFingerprint", Some("left-thumb"), "finger-add"),
            ("DeleteFingerprint", Some("left-thumb"), "finger-delete"),
            ("OpenEnrolment", None, "fingers-and-face"),
            (
                "SetUserPolicy",
                Some("[methods]\nbiometrics_allowed = false\n"),
                "policy-change",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let id = open_prompt(&on.page, &format!("ask-{n}")).await;
            let started = change(&on.page, &on.socket, &id, (member, finger), None).await;
            assert_eq!(started, None, "{member} waits for the PIN");
            // The call takes the prompt alone, so the page has no word in it.
            call(&on.page, "AskForPin", &(id.as_str(),)).await.unwrap();
            let (request, told) = on.question(None).await;
            assert_eq!(told, reason);
            let mut results = signals(&on.page, "Result").await;
            call(&on.window, "RefusePinRequest", &(request,))
                .await
                .unwrap();
            next_within(&mut results, 5_000).await.expect("a result");
        }
    });
}

#[test]
fn only_the_opener_of_the_prompt_asks_for_the_pin_in_the_window() {
    asking(async |on| {
        let id = open_prompt(&on.page, "ask").await;
        call(&on.page, "OpenEnrolment", &(id.as_str(),))
            .await
            .unwrap();
        // Another connection of the same person.
        assert!(is_error(
            &call(&on.window, "AskForPin", &(id.as_str(),)).await,
            DENIED
        ));
        assert!(on.shown.0.lock().unwrap().is_empty(), "no window opened");
    });
}

#[test]
fn a_change_without_a_reason_is_not_asked_about_in_the_window() {
    asking(async |on| {
        // Nothing runs on the prompt, and then a finger test, which needs no PIN.
        let id = open_prompt(&on.page, "ask").await;
        let ask = async || call(&on.page, "AskForPin", &(id.as_str(),)).await;
        assert!(is_error(&ask().await, INVALID));
        call(&on.page, "TestFingerprint", &(id.as_str(),))
            .await
            .unwrap();
        assert!(is_error(&ask().await, INVALID));
        assert!(on.shown.0.lock().unwrap().is_empty(), "no window opened");
    });
}
