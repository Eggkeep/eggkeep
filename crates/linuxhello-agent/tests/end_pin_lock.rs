//! `EndPinLock` on a real private bus with a fake polkit and a real counter of wrong PINs (ADR-0027, amendment of
//! 2026-12-27, second part; #792): who is asked for the account password, and what happens to the lock. What a real
//! polkit and its dialog do is not tested here.

mod common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::pin::{pin_extras, private_dir};
use common::{call, connect, is_error, my_uid, next_within, pid, run, signals, Daemon};
use linuxhello_agent::bus::polkit::Polkit;
use linuxhello_agent::bus::{serve_with_extras, Extras};
use linuxhello_agent::methods::pin::KeyProbe;
use linuxhello_agent::pinlock::service::{wall_clock_seconds, LockStatus, PinLockService};
use linuxhello_agent::policy::user_store::UserPolicyStore;
use linuxhello_agent::state::Config;
use linuxhello_tpm_provider::wire::TpmLimits;
use zbus::connection::Builder;
use zbus::interface;
use zbus::OwnedVariant;

/// The fake authority: answers every check with `says`, after `after`, and logs the actions it was asked about.
struct Authority {
    says: Option<bool>,
    after: Duration,
    asked: Arc<Mutex<Vec<String>>>,
}

#[interface(name = "org.freedesktop.PolicyKit1.Authority")]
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
        async_io::Timer::after(self.after).await;
        let mut details = HashMap::new();
        if self.says.is_none() {
            details.insert("polkit.dismissed".to_string(), "true".to_string());
        }
        (self.says == Some(true), false, details)
    }
}

/// A TPM that has counted as many wrong tries of 32 as the number says.
#[derive(Default)]
struct Counted(AtomicU32);

impl KeyProbe for Counted {
    fn key_loads(&self, _uid: u32) -> Option<bool> {
        Some(true)
    }

    fn tpm_limits(&self) -> Option<TpmLimits> {
        Some(TpmLimits {
            counted: self.0.load(Ordering::SeqCst),
            max_tries: 32,
            interval_secs: 7200,
            recovery_secs: 86_400,
        })
    }
}

/// The Agent, a polkit, and the counter in which three wrong PINs lock the PIN for ten minutes.
struct World {
    daemon: Daemon,
    lock: Arc<PinLockService>,
    asked: Arc<Mutex<Vec<String>>>,
    tpm: Arc<Counted>,
    _alive: Vec<zbus::Connection>,
    _dir: tempfile::TempDir,
}

/// A world where polkit answers `says` (`None`: the person closed the dialog); without `polkit` there is none.
async fn world(polkit: bool, says: Option<bool>, after: Duration) -> World {
    let daemon = Daemon::start();
    let dir = private_dir();
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let mut alive = Vec::new();
    if polkit {
        let authority = Authority {
            says,
            after,
            asked: Arc::clone(&asked),
        };
        alive.push(
            Builder::address(daemon.address.as_str())
                .name("org.freedesktop.PolicyKit1")
                .serve_at("/org/freedesktop/PolicyKit1/Authority", authority)
                .build()
                .await
                .expect("serve the fake polkit"),
        );
    }
    let (extras, _socket) = pin_extras(dir.path());
    let lock = extras.pin_lock.clone().unwrap();
    let tpm = Arc::new(Counted::default());
    let service = serve_with_extras(
        Builder::address(daemon.address.as_str()),
        Config::new(vec![]),
        Some(UserPolicyStore::new(dir.path().join("users"))),
        Extras {
            polkit: Some(Polkit::on_bus(daemon.address.clone())),
            key_probe: Some(Arc::clone(&tpm) as Arc<dyn KeyProbe>),
            ..extras
        },
    )
    .await
    .expect("serve the Agent");
    alive.push(service);
    World {
        daemon,
        lock,
        asked,
        tpm,
        _alive: alive,
        _dir: dir,
    }
}

impl World {
    /// Three wrong PINs of the caller, which lock the PIN.
    fn lock_the_pin(&self) {
        for _ in 0..3 {
            self.lock
                .record_failure(my_uid(), wall_clock_seconds())
                .unwrap();
        }
        assert!(self.locked());
    }

    /// Whether the caller's PIN is locked now.
    fn locked(&self) -> bool {
        self.lock.status_of(my_uid(), wall_clock_seconds()) != LockStatus::Unlocked
    }
}

/// Opens a prompt named `name` for `subject`; returns its id.
async fn prompt(client: &zbus::Connection, name: &str, subject: u32) -> String {
    let id = pid(name);
    call(client, "OpenPrompt", &(id.as_str(), i64::from(subject)))
        .await
        .expect("open");
    call(client, "Subscribe", &(id.as_str(),))
        .await
        .expect("subscribe");
    id
}

/// Calls `EndPinLock` on a new prompt and returns the `(result, reason)` of its `Result`.
async fn end(client: &zbus::Connection, name: &str) -> (String, String) {
    let id = prompt(client, name, my_uid()).await;
    let mut heard = signals(client, "Result").await;
    call(client, "EndPinLock", &(id.as_str(),))
        .await
        .expect("it starts");
    let signal = next_within(&mut heard, 5_000).await.expect("a Result");
    let (_p, result, reason, _s): (String, String, String, u32) =
        signal.body().deserialize().unwrap();
    call(client, "ClosePrompt", &(id.as_str(),))
        .await
        .expect("close");
    (result, reason)
}

#[test]
fn ending_a_pin_lock_needs_the_account_password() {
    run(async {
        for (polkit, says, result, reason) in [
            (true, Some(false), "failure", "not-recognised"),
            (true, None, "cancelled", ""),
            (false, None, "failure", ""),
        ] {
            let world = world(polkit, says, Duration::ZERO).await;
            world.lock_the_pin();
            let client = connect(&world.daemon).await;
            let ended = end(&client, "end").await;
            assert_eq!(ended, (result.to_string(), reason.to_string()));
            assert!(world.locked(), "{result}: the lock stays");
        }
        let world = world(true, Some(true), Duration::ZERO).await;
        world.lock_the_pin();
        let client = connect(&world.daemon).await;
        assert_eq!(end(&client, "end").await.0, "success");
        assert!(!world.locked());
        assert_eq!(
            *world.asked.lock().unwrap(),
            ["io.github.LinuxHello.end-pin-lock"]
        );
    });
}

#[test]
fn ending_a_lock_that_is_not_there_asks_for_no_password() {
    run(async {
        let world = world(true, Some(true), Duration::ZERO).await;
        let client = connect(&world.daemon).await;
        let id = prompt(&client, "end", my_uid()).await;
        let result = call(&client, "EndPinLock", &(id.as_str(),)).await;
        assert!(
            is_error(&result, "io.github.LinuxHello.Error.InvalidArgument"),
            "{result:?}"
        );
        // A second time before the right PIN: refused, and nobody is asked either.
        world.lock_the_pin();
        assert_eq!(end(&client, "first").await.0, "success");
        world.lock_the_pin();
        let result = call(&client, "EndPinLock", &(id.as_str(),)).await;
        assert!(
            is_error(&result, "io.github.LinuxHello.Error.LimitReached"),
            "{result:?}"
        );
        assert!(world.locked());
        assert_eq!(world.asked.lock().unwrap().len(), 1);
        // The right PIN gives it back.
        world.lock.record_pin_success(my_uid()).unwrap();
        world.lock_the_pin();
        assert_eq!(end(&client, "second").await.0, "success");
    });
}

#[test]
fn two_prompts_end_a_lock_only_once() {
    run(async {
        let world = world(true, Some(true), Duration::from_millis(500)).await;
        world.lock_the_pin();
        let client = connect(&world.daemon).await;
        let (one, two) = (
            prompt(&client, "one", my_uid()).await,
            prompt(&client, "two", my_uid()).await,
        );
        let mut heard = signals(&client, "Result").await;
        call(&client, "EndPinLock", &(one.as_str(),))
            .await
            .expect("the first starts");
        async_io::Timer::after(Duration::from_millis(250)).await;
        call(&client, "EndPinLock", &(two.as_str(),))
            .await
            .expect("the second starts, while the first waits for the password");
        let mut results = Vec::new();
        for n in 0..2 {
            let signal = next_within(&mut heard, 5_000).await.expect("a Result");
            let (_p, result, _r, _s): (String, String, String, u32) =
                signal.body().deserialize().unwrap();
            results.push(result);
            if n == 0 {
                // Somebody types wrong PINs again before the second password is there.
                world.lock_the_pin();
            }
        }
        assert_eq!(results, ["success", "failure"]);
        assert!(world.locked());
    });
}

#[test]
fn nobody_ends_the_lock_of_another_user_except_root() {
    if my_uid() == 0 {
        return;
    }
    run(async {
        let world = world(true, Some(true), Duration::ZERO).await;
        let (owner, other) = (connect(&world.daemon).await, connect(&world.daemon).await);
        world.lock_the_pin();
        // Another connection's prompt, and a prompt for another user: one text for both.
        let id = prompt(&owner, "mine", my_uid()).await;
        let result = call(&other, "EndPinLock", &(id.as_str(),)).await;
        assert!(
            is_error(&result, "io.github.LinuxHello.Error.Denied"),
            "{result:?}"
        );
        let foreign = pid("foreign");
        let opened = call(&owner, "OpenPrompt", &(foreign.as_str(), 4_000_000_i64)).await;
        if opened.is_ok() {
            let result = call(&owner, "EndPinLock", &(foreign.as_str(),)).await;
            assert!(
                is_error(&result, "io.github.LinuxHello.Error.Denied"),
                "{result:?}"
            );
        }
        assert!(world.locked());
        assert!(world.asked.lock().unwrap().is_empty());
    });
}

/// P-36, #843: see `docs/security/properties.md`.
#[test]
fn the_account_password_ends_a_paused_pin() {
    run(async {
        // Without the right password the pause stays.
        let refused = world(true, Some(false), Duration::ZERO).await;
        refused.tpm.0.store(16, Ordering::SeqCst);
        let client = connect(&refused.daemon).await;
        assert_eq!(end(&client, "end").await.0, "failure");
        assert!(!refused.lock.pause_ended(my_uid()));

        let world = world(true, Some(true), Duration::ZERO).await;
        let client = connect(&world.daemon).await;
        // One password ends the pause and the person's own lock.
        world.tpm.0.store(16, Ordering::SeqCst);
        world.lock_the_pin();
        assert_eq!(end(&client, "both").await.0, "success");
        assert!(world.lock.pause_ended(my_uid()));
        assert!(!world.locked());
        assert_eq!(
            *world.asked.lock().unwrap(),
            ["io.github.LinuxHello.end-pin-lock"]
        );
        // What the password cannot do is said before anybody is asked for it.
        let refused = |name: &'static str, error: &'static str| {
            let client = &client;
            async move {
                let id = prompt(client, name, my_uid()).await;
                let result = call(client, "EndPinLock", &(id.as_str(),)).await;
                let error = format!("io.github.LinuxHello.Error.{error}");
                assert!(is_error(&result, &error), "{name}: {result:?}");
            }
        };
        refused("tries-left", "InvalidArgument").await;
        for _ in 0..3 {
            world.lock.reserve_pause_try(my_uid()).unwrap().failed();
        }
        refused("used-up", "LimitReached").await;
        world.lock.pause_over();
        world.tpm.0.store(31, Ordering::SeqCst);
        refused("last-try", "LimitReached").await;
        assert_eq!(world.asked.lock().unwrap().len(), 1);
    });
}
