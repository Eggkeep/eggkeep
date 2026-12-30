use std::sync::atomic::AtomicBool;
use std::thread::JoinHandle;
use std::time::Instant;

use linuxhello_dbus::{AuthMethod, PromptReason};

use super::*;
use crate::methods::pin::VerifyError;
use crate::pinlock::service::{Limits, PauseTry};
use crate::pinlock::store::PinLockFile;

/// A unit that records its calls. Like systemd it starts no second window while one runs, and a window that starts
/// reads its request from the desk, unless it is `slow`.
struct FakeUnit {
    desk: Arc<Desk>,
    starts: bool,
    runs: AtomicBool,
    slow: AtomicBool,
    /// Whether a stopped window does not go.
    lingers: AtomicBool,
    ended: AtomicBool,
    calls: Mutex<Vec<(&'static str, u32)>>,
}

impl WindowUnit for FakeUnit {
    fn start(&self, uid: u32) -> bool {
        if self.starts
            && !self.runs.swap(true, Ordering::SeqCst)
            && !self.slow.load(Ordering::SeqCst)
        {
            self.desk.read(uid);
        }
        self.calls.lock().unwrap().push(("start", uid));
        self.starts
    }

    fn stop(&self, uid: u32) {
        self.runs.store(false, Ordering::SeqCst);
        self.calls.lock().unwrap().push(("stop", uid));
    }

    fn ended(&self, _uid: u32) -> bool {
        self.ended.load(Ordering::SeqCst)
            || !(self.runs.load(Ordering::SeqCst) || self.lingers.load(Ordering::SeqCst))
    }
}

/// A presence check over a fake unit.
struct Rig {
    desk: Arc<Desk>,
    unit: Arc<FakeUnit>,
    presence: Arc<WindowPresence>,
}

type Asked = JoinHandle<Result<Gesture, NoGesture>>;
type Picked = JoinHandle<Result<(Gesture, usize), NoGesture>>;

fn two_accounts() -> Vec<Account> {
    ["alice@work", "alice@home"]
        .map(|name| Account {
            name: name.into(),
            display_name: "Alice".into(),
            created_at: 1_000,
        })
        .to_vec()
}

impl Rig {
    fn new(starts: bool) -> Self {
        let desk = Arc::new(Desk::default());
        let unit = Arc::new(FakeUnit {
            desk: Arc::clone(&desk),
            starts,
            runs: AtomicBool::new(false),
            slow: AtomicBool::new(false),
            lingers: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            calls: Mutex::default(),
        });
        let presence = Arc::new(WindowPresence::new(
            Arc::clone(&desk),
            Arc::clone(&unit) as Arc<dyn WindowUnit>,
            Arc::new(|uid| uid == 1000),
        ));
        Self {
            desk,
            unit,
            presence,
        }
    }

    /// Asks on a thread and returns once the request waits and its window has been started: no window
    /// can answer before that.
    fn ask(&self, uid: u32, rp_id: &'static str, cancel: &Cancel) -> (Waiting, Asked) {
        let before = self.calls().len();
        let (presence, cancel) = (Arc::clone(&self.presence), cancel.clone());
        let asked = std::thread::spawn(move || presence.ask(uid, rp_id, &cancel));
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            match self.desk.waiting(uid) {
                Some(waiting) if waiting.rp_id == rp_id && self.calls().len() > before => {
                    return (waiting, asked)
                }
                _ => assert!(Instant::now() < until, "the request never waited"),
            }
            std::thread::yield_now();
        }
    }

    /// Asks user 1000 on a thread to pick one of two accounts, and returns once the request waits.
    fn ask_which(&self, cancel: &Cancel) -> (Waiting, Picked) {
        let before = self.calls().len();
        let (presence, cancel) = (Arc::clone(&self.presence), cancel.clone());
        let asked = std::thread::spawn(move || {
            presence.ask_which(1000, "example.org", &two_accounts(), &cancel)
        });
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            match self.desk.waiting(1000) {
                Some(waiting) if self.calls().len() > before => return (waiting, asked),
                _ => assert!(Instant::now() < until, "the request never waited"),
            }
            std::thread::yield_now();
        }
    }

    /// Waits until `count` windows have been started.
    fn starts_become(&self, count: usize) {
        let until = Instant::now() + Duration::from_secs(10);
        while self.calls().iter().filter(|c| c.0 == "start").count() < count {
            assert!(Instant::now() < until, "not started: {:?}", self.calls());
            std::thread::yield_now();
        }
    }

    fn calls(&self) -> Vec<(&'static str, u32)> {
        self.unit.calls.lock().unwrap().clone()
    }
}

#[test]
fn one_request_starts_the_window_takes_one_gesture_and_stops_it() {
    let rig = Rig::new(true);
    assert!(rig.desk.waiting_uids().is_empty());
    let (waiting, asked) = rig.ask(1000, "example.org", &Cancel::default());
    assert_eq!(rig.desk.waiting_uids(), BTreeSet::from([1000]));
    rig.desk
        .answer(1000, waiting.request, Ok(Gesture::Match))
        .unwrap();
    assert!(matches!(asked.join().unwrap(), Ok(Gesture::Match)));
    assert_eq!(rig.calls(), [("start", 1000), ("stop", 1000)]);
    assert!(rig.desk.waiting_uids().is_empty());
}

#[test]
fn the_persons_refusal_ends_the_request_without_a_gesture() {
    let rig = Rig::new(true);
    let (waiting, asked) = rig.ask(1000, "example.org", &Cancel::default());
    rig.desk
        .answer(1000, waiting.request, Err(NoGesture::Refused))
        .unwrap();
    assert!(matches!(asked.join().unwrap(), Err(NoGesture::Refused)));
    assert_eq!(rig.calls(), [("start", 1000), ("stop", 1000)]);
}

#[test]
fn a_window_that_ends_without_an_answer_refuses_the_request() {
    let rig = Rig::new(true);
    let (_, asked) = rig.ask(1000, "example.org", &Cancel::default());
    rig.unit.ended.store(true, Ordering::SeqCst);
    // Far below the 120 seconds that a request without an answer may take.
    let until = Instant::now() + Duration::from_secs(10);
    while !asked.is_finished() {
        assert!(Instant::now() < until, "the request still waits");
        std::thread::sleep(CANCEL_POLL);
    }
    assert!(matches!(asked.join().unwrap(), Err(NoGesture::Refused)));
    assert!(rig.desk.waiting_uids().is_empty());
}

#[test]
fn an_answer_that_came_before_the_window_ended_counts() {
    let rig = Rig::new(true);
    let (waiting, asked) = rig.ask(1000, "example.org", &Cancel::default());
    rig.desk
        .answer(1000, waiting.request, Ok(Gesture::Match))
        .unwrap();
    rig.unit.ended.store(true, Ordering::SeqCst);
    assert!(matches!(asked.join().unwrap(), Ok(Gesture::Match)));
}

#[test]
fn a_second_gesture_for_one_request_is_refused() {
    let desk = Desk::default();
    let (request, receiver, _) = desk.put(1000, "example.org", true, &[], &[]).unwrap();
    desk.answer(1000, request, Err(NoGesture::Refused)).unwrap();
    // The first answer has not been read yet, and still it is the only one.
    assert_eq!(
        desk.answer(1000, request, Ok(Gesture::Match)),
        Err(ApiError::Denied)
    );
    assert!(desk.waiting_uids().is_empty());
    assert!(matches!(
        receiver.recv(),
        Ok((Err(NoGesture::Refused), None))
    ));
    assert!(receiver.recv().is_err());
}

#[test]
fn a_gesture_for_an_ended_request_is_refused() {
    let rig = Rig::new(true);
    let cancel = Cancel::default();
    let (ended, asked) = rig.ask(1000, "example.org", &cancel);
    cancel.fire();
    assert!(asked.join().unwrap().is_err());
    assert_eq!(
        rig.desk.answer(1000, ended.request, Ok(Gesture::Match)),
        Err(ApiError::Denied)
    );

    // Nor does it count for the next request, not even for the same website.
    let (waiting, asked) = rig.ask(1000, "example.org", &Cancel::default());
    assert_ne!(waiting.request, ended.request);
    assert_eq!(
        rig.desk.answer(1000, ended.request, Ok(Gesture::Match)),
        Err(ApiError::Denied)
    );
    assert_eq!(rig.desk.waiting(1000), Some(waiting.clone()));
    rig.desk
        .answer(1000, waiting.request, Ok(Gesture::Match))
        .unwrap();
    assert!(asked.join().unwrap().is_ok());
}

#[test]
fn a_gesture_for_another_users_request_is_refused() {
    let desk = Desk::default();
    let (first, _first, _) = desk.put(1000, "example.org", true, &[], &[]).unwrap();
    let (second, _second, _) = desk.put(1001, "example.org", true, &[], &[]).unwrap();
    assert_ne!(first, second);
    for (uid, request) in [(1000, second), (1001, first), (1002, first)] {
        assert_eq!(
            desk.answer(uid, request, Ok(Gesture::Match)),
            Err(ApiError::Denied)
        );
    }
    assert_eq!(desk.waiting_uids(), BTreeSet::from([1000, 1001]));
}

#[test]
fn a_window_that_does_not_start_refuses_the_request() {
    let rig = Rig::new(false);
    let answer = rig.presence.ask(1000, "example.org", &Cancel::default());
    assert!(matches!(answer, Err(NoGesture::Refused)));
    assert!(rig.desk.waiting_uids().is_empty());
}

#[test]
fn a_unit_that_panics_leaves_no_request_waiting() {
    struct Panics;
    impl WindowUnit for Panics {
        fn start(&self, _uid: u32) -> bool {
            panic!("on purpose");
        }
        fn stop(&self, _uid: u32) {}
    }
    let desk = Arc::new(Desk::default());
    let presence = WindowPresence::new(Arc::clone(&desk), Arc::new(Panics), Arc::new(|_| true));
    let (done, ended) = channel();
    std::thread::spawn(move || {
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            presence
                .ask(1000, "example.org", &Cancel::default())
                .is_ok()
        }));
        done.send(ran.is_err())
    });
    assert_eq!(ended.recv_timeout(Duration::from_secs(10)), Ok(true));
    assert!(desk.waiting_uids().is_empty());
}

#[test]
fn a_cancelled_request_stops_the_window_and_takes_no_gesture() {
    let rig = Rig::new(true);
    let cancel = Cancel::default();
    let (waiting, asked) = rig.ask(1000, "example.org", &cancel);
    cancel.fire();
    // Whether this gesture comes before or after the request has ended, it is not used.
    let _ = rig.desk.answer(1000, waiting.request, Ok(Gesture::Match));
    assert!(matches!(asked.join().unwrap(), Err(NoGesture::Cancelled)));
    assert_eq!(rig.calls(), [("start", 1000), ("stop", 1000)]);

    // A request that is cancelled before it is shown starts no window.
    let answer = rig.presence.ask(1000, "example.org", &cancel);
    assert!(matches!(answer, Err(NoGesture::Cancelled)));
    assert_eq!(rig.calls().len(), 2);
}

#[test]
fn a_newer_request_gets_a_window_of_its_own() {
    let rig = Rig::new(true);
    let (_, old) = rig.ask(1000, "old.example", &Cancel::default());
    let (new, asked) = rig.ask(1000, "new.example", &Cancel::default());
    rig.starts_become(2);
    // The old request has ended completely, its window is gone, and it has not stopped that of the new one.
    assert!(matches!(old.join().unwrap(), Err(NoGesture::Cancelled)));
    let calls = [("start", 1000), ("stop", 1000), ("start", 1000)];
    assert_eq!(rig.calls(), calls);
    assert_eq!(rig.desk.waiting(1000), Some(new.clone()));
    rig.desk
        .answer(1000, new.request, Ok(Gesture::Match))
        .unwrap();
    assert!(asked.join().unwrap().is_ok());
    assert_eq!(rig.calls().last(), Some(&("stop", 1000)));
}

/// R-36: the older window is asked to go, and if it stays the new request still ends in the same way.
#[test]
fn a_window_that_is_slow_to_go_holds_up_no_other_user() {
    let rig = Rig::new(true);
    rig.unit.lingers.store(true, Ordering::SeqCst);
    let (cancel, other) = (Cancel::default(), Cancel::default());
    let (_, old) = rig.ask(1000, "old.example", &Cancel::default());
    let (_, new) = rig.ask(1000, "new.example", &cancel);
    let asked = Instant::now();
    let (_, neighbour) = rig.ask(1001, "example.org", &other);
    assert!(asked.elapsed() < STOP_LIMIT / 2, "{:?}", asked.elapsed());
    let calls = [("start", 1000), ("stop", 1000), ("start", 1001)];
    assert_eq!(rig.calls(), calls);
    rig.starts_become(3);
    assert_eq!(rig.calls().last(), Some(&("start", 1000)));
    cancel.fire();
    other.fire();
    for ended in [old, new, neighbour] {
        assert!(matches!(ended.join().unwrap(), Err(NoGesture::Cancelled)));
    }
}

/// R-36: what the older window read last does not count for the window that comes after it.
#[test]
fn a_look_of_the_older_window_does_not_start_the_reader() {
    let (s, reader) = sensor_rig(true, true, &[MethodEnd::Success]);
    s.rig.unit.slow.store(true, Ordering::SeqCst);
    s.rig.unit.lingers.store(true, Ordering::SeqCst);
    let (_, old) = s.rig.ask(1000, "old.example", &Cancel::default());
    let (_, asked) = s.rig.ask(1000, "new.example", &Cancel::default());
    s.rig.desk.read(1000);
    s.rig.unit.lingers.store(false, Ordering::SeqCst);
    s.rig.starts_become(2);
    std::thread::sleep(CANCEL_POLL * 5);
    assert_eq!(reader.scans(), 0, "the new window shows nothing yet");
    s.rig.desk.read(1000);
    assert!(matches!(asked.join().unwrap(), Ok(Gesture::Match)));
    assert!(old.join().unwrap().is_err());
}

/// R-36: a request that ends while the older window goes starts no window.
#[test]
fn a_request_cancelled_before_its_window_starts_none() {
    let rig = Rig::new(true);
    rig.unit.lingers.store(true, Ordering::SeqCst);
    let cancel = Cancel::default();
    let (_, old) = rig.ask(1000, "old.example", &Cancel::default());
    let (_, asked) = rig.ask(1000, "new.example", &cancel);
    cancel.fire();
    assert!(matches!(asked.join().unwrap(), Err(NoGesture::Cancelled)));
    assert!(old.join().unwrap().is_err());
    let calls = [("start", 1000), ("stop", 1000), ("stop", 1000)];
    assert_eq!(rig.calls(), calls);
}

#[test]
fn the_key_offers_verification_only_to_a_user_with_a_pin() {
    let rig = Rig::new(true);
    assert!(rig.presence.can_verify(1000));
    assert!(!rig.presence.can_verify(1001));
}

/// A verifier that stretches every PIN to the same value; it counts how often it was asked and can
/// wait for a word.
struct Scripted {
    asked: Mutex<u32>,
    broken: bool,
    /// Whether every PIN is paused.
    paused: AtomicBool,
    /// Runs while the PIN is being stretched.
    during: Box<dyn Fn() + Send + Sync>,
}

impl PinVerifier for Scripted {
    fn available(&self, _uid: u32) -> bool {
        true
    }

    fn verify(&self, _uid: u32, _pin: &[u8]) -> Result<bool, VerifyError> {
        panic!("a passkey request needs the stretched PIN");
    }

    fn stretched(
        &self,
        _uid: u32,
        _pin: &[u8],
    ) -> Result<linuxhello_tpm_provider::wire::Auth, VerifyError> {
        *self.asked.lock().unwrap() += 1;
        (self.during)();
        if self.broken {
            return Err(VerifyError);
        }
        Ok(Zeroizing::new([7; 32]))
    }

    fn held_back_for(&self, _uid: u32) -> Option<u32> {
        self.paused.load(Ordering::SeqCst).then_some(7_200)
    }

    fn pause_try(&self, uid: u32) -> Result<Option<PauseTry>, VerifyError> {
        self.held_back_for(uid)
            .map_or(Ok(None), |_| Err(VerifyError))
    }
}

/// A rig that takes PINs. One wrong PIN locks the user out for ten minutes.
struct PinRig {
    rig: Rig,
    inbox: Arc<PinInbox>,
    lock: Arc<PinLockService>,
    verifier: Arc<Scripted>,
    _dir: tempfile::TempDir,
}

fn pin_rig(broken: bool, during: impl Fn(&Desk) + Send + Sync + 'static) -> PinRig {
    let mut rig = Rig::new(true);
    let dir = crate::private_tempdir();
    let me = rustix::process::getuid().as_raw();
    let lock = Arc::new(PinLockService::start(
        PinLockFile::new(dir.path().join("pinlock.toml"), me),
        Limits {
            max_attempts: 1,
            lockout_secs: 600,
            max_lockout_secs: 86_400,
        },
    ));
    let inbox = Arc::new(PinInbox::default());
    let desk = Arc::clone(&rig.desk);
    let verifier = Arc::new(Scripted {
        asked: Mutex::new(0),
        broken,
        paused: AtomicBool::new(false),
        during: Box::new(move || during(&desk)),
    });
    let presence = WindowPresence::new(
        Arc::clone(&rig.desk),
        Arc::clone(&rig.unit) as Arc<dyn WindowUnit>,
        Arc::new(|_| true),
    )
    .with_pin(PinCheck {
        inbox: Arc::clone(&inbox),
        lock: Arc::clone(&lock),
        verifier: Arc::clone(&verifier) as Arc<dyn PinVerifier>,
        clock: || 1_000,
    });
    rig.presence = Arc::new(presence);
    PinRig {
        rig,
        inbox,
        lock,
        verifier,
        _dir: dir,
    }
}

impl PinRig {
    /// Sends `pin` for request `request` of user 1000; whether anything waited for it.
    fn send(&self, request: u64, pin: &[u8]) -> bool {
        self.inbox
            .deliver_to(&pin_target(1000, request), Zeroizing::new(pin.to_vec()))
    }

    fn asked(&self) -> u32 {
        *self.verifier.asked.lock().unwrap()
    }
}

#[test]
fn a_pin_answers_the_request_with_the_stretched_pin_and_its_counted_try() {
    let s = pin_rig(false, |_| {});
    let typed = || {
        let (waiting, asked) = s.rig.ask(1000, "example.org", &Cancel::default());
        assert!(s.send(waiting.request, b"1234"));
        match asked.join().unwrap() {
            Ok(Gesture::Pin(pin)) => pin,
            _ => panic!("the request got no PIN"),
        }
    };
    let pin = typed();
    assert!(*pin.auth == [7; 32]);
    assert_eq!(s.rig.calls(), [("start", 1000), ("stop", 1000)]);
    // The one try there is runs until the TPM has answered.
    assert!(s.lock.reserve(1000, 1_000).is_err(), "the try is counted");
    drop(pin);
    assert!(s.lock.reserve(1000, 1_000).is_ok(), "no answer, no count");
    // The answer settles it.
    assert!(typed().settle(Some(true)));
    assert!(s.lock.check(1000, 1_000).is_ok());
    assert!(!typed().settle(Some(false)));
    assert!(s.lock.check(1000, 1_000).is_err(), "the wrong PIN counts");
}

#[test]
fn a_locked_user_is_refused_before_the_tpm_is_asked() {
    let s = pin_rig(false, |_| {});
    s.lock.record_failure(1000, 1_000).unwrap();
    let (waiting, asked) = s.rig.ask(1000, "example.org", &Cancel::default());
    assert!(s.send(waiting.request, b"1234"));
    assert!(matches!(asked.join().unwrap(), Err(NoGesture::Refused)));
    assert_eq!(s.asked(), 0);
}

#[test]
fn a_passkey_request_takes_no_pin_while_it_is_paused() {
    // P-36, #846.
    let s = pin_rig(false, |_| {});
    s.verifier.paused.store(true, Ordering::SeqCst);
    let cancel = Cancel::default();
    let (waiting, asked) = s.rig.ask(1000, "example.org", &cancel);
    assert!(!waiting.takes_pin);
    assert_eq!(waiting.notices, ["pin-paused"], "the window can say why");
    assert!(!s.send(waiting.request, b"1234"), "nothing waits for a PIN");
    cancel.fire();
    assert!(asked.join().unwrap().is_err());
    assert_eq!(s.asked(), 0);

    s.verifier.paused.store(false, Ordering::SeqCst);
    let (waiting, asked) = s.rig.ask(1000, "example.org", &Cancel::default());
    assert!(waiting.takes_pin && waiting.notices.is_empty());
    // A pause that begins while the window is open: the PIN is refused, and its try goes back.
    s.verifier.paused.store(true, Ordering::SeqCst);
    assert!(s.send(waiting.request, b"1234"));
    assert!(matches!(asked.join().unwrap(), Err(NoGesture::Refused)));
    assert_eq!(s.asked(), 0);
    assert!(s.lock.reserve(1000, 1_000).is_ok());
}

#[test]
fn a_pin_that_cannot_be_stretched_refuses_the_request_and_counts_nothing() {
    let s = pin_rig(true, |_| {});
    let (waiting, asked) = s.rig.ask(1000, "example.org", &Cancel::default());
    assert!(s.send(waiting.request, b"1234"));
    assert!(matches!(asked.join().unwrap(), Err(NoGesture::Refused)));
    assert_eq!(s.asked(), 1);
    assert!(s.lock.check(1000, 1_000).is_ok());
}

#[test]
fn a_pin_that_arrives_after_the_request_ended_is_dropped() {
    let s = pin_rig(false, |_| {});
    let cancel = Cancel::default();
    let (ended, asked) = s.rig.ask(1000, "example.org", &cancel);
    cancel.fire();
    assert!(asked.join().unwrap().is_err());
    assert!(!s.send(ended.request, b"1234"));

    // Nor does it reach the next request.
    let cancel = Cancel::default();
    let (_, asked) = s.rig.ask(1000, "example.org", &cancel);
    assert!(!s.send(ended.request, b"1234"));
    cancel.fire();
    assert!(asked.join().unwrap().is_err());
    assert_eq!(s.asked(), 0);
}

#[test]
fn a_refusal_while_the_pin_is_stretched_wins_over_the_pin() {
    let s = pin_rig(false, |desk| {
        let request = desk.waiting(1000).expect("it waits").request;
        desk.answer(1000, request, Err(NoGesture::Refused)).unwrap();
    });
    let (waiting, asked) = s.rig.ask(1000, "example.org", &Cancel::default());
    assert!(s.send(waiting.request, b"1234"));
    assert!(matches!(asked.join().unwrap(), Err(NoGesture::Refused)));
    assert_eq!(s.asked(), 1);
}

#[test]
fn a_pin_announced_for_a_users_own_prompt_never_reaches_a_passkey_request() {
    let s = pin_rig(false, |_| {});
    let cancel = Cancel::default();
    // A user who is not the account the Agent, here this test, runs as.
    let user = rustix::process::getuid().as_raw() + 1;
    let (waiting, asked) = s.rig.ask(user, "example.org", &cancel);
    let own = pin_target(user, waiting.request);
    // `ExpectPin` names its caller as the opener: here a user who guessed the prompt's id.
    let guessed = PinTarget {
        opener: user,
        prompt: own.prompt.clone(),
    };
    assert!(!s
        .inbox
        .deliver_to(&guessed, Zeroizing::new(b"1234".to_vec())));
    assert!(
        s.rig.desk.waiting(user).is_some(),
        "the request still waits"
    );
    cancel.fire();
    assert!(asked.join().unwrap().is_err());
    assert_eq!(s.asked(), 0);
}

/// What the scripted reader has seen, shared by every scan of a rig.
#[derive(Default)]
struct Reader {
    /// How the next scans end; with none left a scan runs until it is cancelled.
    ends: Mutex<Vec<MethodEnd>>,
    /// How many scans have started.
    scans: AtomicU64,
    /// Whether a scan holds the reader now.
    held: AtomicBool,
    /// Whether two scans ever held it at once.
    shared: AtomicBool,
}

impl Reader {
    fn scans(&self) -> u64 {
        self.scans.load(Ordering::SeqCst)
    }

    /// Waits until `scans` scans have started.
    fn wait_for_scans(&self, scans: u64) {
        let until = Instant::now() + Duration::from_secs(10);
        while self.scans() < scans {
            assert!(Instant::now() < until, "the reader never started");
            std::thread::yield_now();
        }
    }
}

/// One scan on the scripted reader.
struct Scan(Arc<Reader>);

impl Method for Scan {
    fn kind(&self) -> AuthMethod {
        AuthMethod::Fingerprint
    }

    fn available(&self) -> bool {
        true
    }

    fn run(&mut self, cancel: &Stop) -> MethodEnd {
        if self.0.held.swap(true, Ordering::SeqCst) {
            self.0.shared.store(true, Ordering::SeqCst);
        }
        self.0.scans.fetch_add(1, Ordering::SeqCst);
        let end = self.0.ends.lock().unwrap().pop();
        let end = end.unwrap_or_else(|| {
            while !cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(1));
            }
            // Giving the reader back takes a moment.
            std::thread::sleep(Duration::from_millis(50));
            MethodEnd::Cancelled
        });
        self.0.held.store(false, Ordering::SeqCst);
        end
    }
}

/// A rig that takes PINs and runs a reader whose scans end as `ends` says.
fn sensor_rig(allowed: bool, opens: bool, ends: &[MethodEnd]) -> (PinRig, Arc<Reader>) {
    let mut s = pin_rig(false, |_| {});
    let reader = Arc::new(Reader::default());
    *reader.ends.lock().unwrap() = ends.iter().rev().copied().collect();
    let scans = Arc::clone(&reader);
    let sensor = SensorCheck::new(
        Arc::new(move |_| allowed),
        Arc::new(move |_| opens),
        Arc::new(move |_| Some(Box::new(Scan(Arc::clone(&scans))) as Box<dyn Method>)),
    );
    let presence = Arc::into_inner(std::mem::replace(
        &mut s.rig.presence,
        Rig::new(true).presence,
    ));
    s.rig.presence = Arc::new(presence.expect("the only holder").with_sensor(sensor));
    (s, reader)
}

/// The PIN answers `waiting`, which so still waited.
fn the_pin_still_answers(s: &PinRig, waiting: &Waiting, asked: Asked) {
    assert!(s.send(waiting.request, b"1234"));
    assert!(matches!(asked.join().unwrap(), Ok(Gesture::Pin(_))));
}

#[test]
fn a_fingerprint_match_answers_the_waiting_request() {
    // The second touch is the right one.
    let missed = MethodEnd::Failure(PromptReason::NotRecognised);
    let (s, reader) = sensor_rig(true, true, &[missed, MethodEnd::Success]);
    let (presence, cancel) = (Arc::clone(&s.rig.presence), Cancel::default());
    let token = cancel.clone();
    let asked = std::thread::spawn(move || presence.ask(1000, "example.org", &token));
    let until = Instant::now() + Duration::from_secs(10);
    while !asked.is_finished() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(1));
    }
    // Ends a request that no match has answered, so that the test fails and does not hang.
    cancel.fire();
    assert!(matches!(asked.join().unwrap(), Ok(Gesture::Match)));
    assert_eq!(reader.scans(), 2);
    assert_eq!(s.asked(), 0, "no PIN was needed");
    assert_eq!(s.rig.calls(), [("start", 1000), ("stop", 1000)]);
}

/// R-36: a finger names no request, so none counts while the window may still show another one.
#[test]
fn the_reader_waits_until_the_window_has_read_its_request() {
    let (s, reader) = sensor_rig(true, true, &[MethodEnd::Success]);
    s.rig.unit.slow.store(true, Ordering::SeqCst);
    let (_, asked) = s.rig.ask(1000, "example.org", &Cancel::default());
    std::thread::sleep(CANCEL_POLL * 5);
    assert_eq!(reader.scans(), 0, "the window shows nothing yet");
    assert!(!asked.is_finished());
    s.rig.desk.read(1000);
    assert!(matches!(asked.join().unwrap(), Ok(Gesture::Match)));
}

#[test]
fn a_finger_still_answers_a_passkey_request_while_the_pin_is_paused() {
    // P-36, #846.
    let (s, _reader) = sensor_rig(true, true, &[MethodEnd::Success]);
    s.verifier.paused.store(true, Ordering::SeqCst);
    let answer = s.rig.presence.ask(1000, "example.org", &Cancel::default());
    assert!(matches!(answer, Ok(Gesture::Match)));
}

#[test]
fn the_reader_stays_off_while_a_match_would_open_nothing() {
    let (s, reader) = sensor_rig(true, false, &[MethodEnd::Success]);
    let (waiting, asked) = s.rig.ask(1000, "example.org", &Cancel::default());
    // Long enough for a scan that starts by mistake to answer.
    std::thread::sleep(Duration::from_millis(100));
    the_pin_still_answers(&s, &waiting, asked);
    assert_eq!(reader.scans(), 0);
}

/// A reader that needs time to start: it is ready only once the test says so.
struct SlowScan {
    /// Whether it can be used at all.
    usable: bool,
    /// Set by the test: the reader has started.
    up: Arc<std::sync::atomic::AtomicBool>,
}

impl Method for SlowScan {
    fn kind(&self) -> AuthMethod {
        AuthMethod::Fingerprint
    }

    fn available(&self) -> bool {
        self.usable
    }

    fn run(&mut self, cancel: &Stop) -> MethodEnd {
        self.run_ready(cancel, &|| ())
    }

    fn run_ready(&mut self, cancel: &Stop, ready: &dyn Fn()) -> MethodEnd {
        let mut told = false;
        while !cancel.is_cancelled() {
            if !told && self.up.load(Ordering::SeqCst) {
                ready();
                told = true;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        MethodEnd::Cancelled
    }
}

/// A rig with a [`SlowScan`], and the switch that says that it has started.
fn slow_rig(usable: bool) -> (PinRig, Arc<std::sync::atomic::AtomicBool>) {
    let mut s = pin_rig(false, |_| {});
    let up = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started = Arc::clone(&up);
    let sensor = SensorCheck::new(
        Arc::new(|_| true),
        Arc::new(|_| true),
        Arc::new(move |_| {
            let up = Arc::clone(&started);
            Some(Box::new(SlowScan { usable, up }) as Box<dyn Method>)
        }),
    );
    let presence = Arc::into_inner(std::mem::replace(
        &mut s.rig.presence,
        Rig::new(true).presence,
    ));
    s.rig.presence = Arc::new(presence.expect("the only holder").with_sensor(sensor));
    (s, up)
}

/// Waits until the window of user 1000 would show `reader`.
fn wait_for_reader(s: &PinRig, reader: crate::passkey::window::Reader) {
    let until = Instant::now() + Duration::from_secs(10);
    while s.rig.desk.waiting(1000).map(|w| w.reader) != Some(reader) {
        assert!(Instant::now() < until, "never {reader:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn the_window_learns_that_the_reader_is_starting() {
    let (s, up) = slow_rig(true);
    let (waiting, asked) = s.rig.ask(1000, "example.org", &Cancel::default());
    wait_for_reader(&s, crate::passkey::window::Reader::Starting);
    // It is not said to be ready before it is: a touch would be lost.
    std::thread::sleep(Duration::from_millis(50));
    wait_for_reader(&s, crate::passkey::window::Reader::Starting);
    up.store(true, Ordering::SeqCst);
    wait_for_reader(&s, crate::passkey::window::Reader::Ready);
    the_pin_still_answers(&s, &waiting, asked);
}

#[test]
fn without_a_usable_reader_nothing_is_announced() {
    let (s, _up) = slow_rig(false);
    let (waiting, asked) = s.rig.ask(1000, "example.org", &Cancel::default());
    for _ in 0..50 {
        let shown = s.rig.desk.waiting(1000).map(|w| w.reader);
        assert_eq!(shown, Some(crate::passkey::window::Reader::Off));
        std::thread::sleep(Duration::from_millis(1));
    }
    the_pin_still_answers(&s, &waiting, asked);
}

#[test]
fn the_reader_stays_off_when_the_policy_forbids_it() {
    let (s, reader) = sensor_rig(false, true, &[MethodEnd::Success]);
    let (waiting, asked) = s.rig.ask(1000, "example.org", &Cancel::default());
    std::thread::sleep(Duration::from_millis(100));
    the_pin_still_answers(&s, &waiting, asked);
    assert_eq!(reader.scans(), 0);
}

#[test]
fn a_finger_that_does_not_match_leaves_the_request_waiting() {
    let missed = MethodEnd::Failure(PromptReason::NotRecognised);
    let (s, reader) = sensor_rig(true, true, &[missed, missed, missed, MethodEnd::Success]);
    let (waiting, asked) = s.rig.ask(1000, "example.org", &Cancel::default());
    reader.wait_for_scans(3);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(reader.scans(), 3, "three touches are all a request gets");
    the_pin_still_answers(&s, &waiting, asked);
}

#[test]
fn a_reader_in_use_leaves_the_pin() {
    let (s, reader) = sensor_rig(true, true, &[MethodEnd::Unavailable, MethodEnd::Success]);
    let (waiting, asked) = s.rig.ask(1000, "example.org", &Cancel::default());
    reader.wait_for_scans(1);
    std::thread::sleep(Duration::from_millis(100));
    the_pin_still_answers(&s, &waiting, asked);
    assert_eq!(reader.scans(), 1, "the reader is not asked for again");
}

#[test]
fn the_reader_is_given_back_when_the_request_ends() {
    // By a cancel, by the person's refusal and by the PIN.
    for end in 0..3 {
        let (s, reader) = sensor_rig(true, true, &[]);
        let cancel = Cancel::default();
        let (waiting, asked) = s.rig.ask(1000, "example.org", &cancel);
        reader.wait_for_scans(1);
        assert!(reader.held.load(Ordering::SeqCst));
        match end {
            0 => cancel.fire(),
            1 => {
                let refused = Err(NoGesture::Refused);
                s.rig.desk.answer(1000, waiting.request, refused).unwrap();
            }
            _ => assert!(s.send(waiting.request, b"1234")),
        }
        let _ = asked.join().unwrap();
        assert!(!reader.held.load(Ordering::SeqCst), "end {end}");
    }
}

#[test]
fn a_newer_request_waits_until_the_reader_is_free() {
    let (s, reader) = sensor_rig(true, true, &[]);
    let (_, old) = s.rig.ask(1000, "old.example", &Cancel::default());
    reader.wait_for_scans(1);
    let cancel = Cancel::default();
    let (_, new) = s.rig.ask(1000, "new.example", &cancel);
    assert!(matches!(old.join().unwrap(), Err(NoGesture::Cancelled)));
    reader.wait_for_scans(2);
    assert!(!reader.shared.load(Ordering::SeqCst), "one scan at a time");
    cancel.fire();
    assert!(new.join().unwrap().is_err());
}

#[test]
fn the_policy_of_the_session_decides_whether_a_fingerprint_may_answer() {
    let dir = tempfile::tempdir().unwrap();
    let may_answer = |admin: &str, user: &str| {
        let (admin_dir, user_file) = (dir.path().join("policy.d"), dir.path().join("user.toml"));
        std::fs::create_dir_all(&admin_dir).unwrap();
        std::fs::write(admin_dir.join("10-admin.toml"), admin).unwrap();
        std::fs::write(&user_file, user).unwrap();
        let me = rustix::process::getuid().as_raw();
        fingerprint_may_answer(&crate::policy::load::load(&admin_dir, &user_file, me))
    };
    let pin_only = "[context.session]\nmethods = [\"pin\"]\n";
    assert!(may_answer("", ""));
    assert!(!may_answer(pin_only, ""));
    assert!(!may_answer("", pin_only));
    assert!(!may_answer("[methods]\nbiometrics_allowed = false\n", ""));
    // The rule of another context says nothing about a passkey.
    assert!(may_answer("[context.sudo]\nmethods = [\"pin\"]\n", ""));
    // A layer that does not parse leaves only the PIN.
    assert!(!may_answer("", "not a policy"));
    assert!(!may_answer("not a policy", ""));
}

#[test]
fn with_several_passkeys_nothing_is_signed_before_one_is_chosen() {
    // A finger that lies on the reader already would match at once.
    let (s, reader) = sensor_rig(true, true, &[MethodEnd::Success]);
    let (waiting, asked) = s.rig.ask_which(&Cancel::default());
    assert_eq!(waiting.accounts, two_accounts());
    let gesture = s.rig.desk.answer(1000, waiting.request, Ok(Gesture::Match));
    assert_eq!(gesture, Err(ApiError::Denied));
    // Longer than the reader needs to start for a request without a choice.
    std::thread::sleep(10 * CANCEL_POLL);
    assert_eq!(reader.scans(), 0, "the reader stays off");
    assert!(s.rig.desk.waiting(1000).is_some(), "it still waits");
    s.rig.desk.choose(1000, waiting.request, 1).unwrap();
    let (gesture, picked) = asked.join().unwrap().expect("the touch counts now");
    assert!(matches!(gesture, Gesture::Match));
    assert_eq!(picked, 1);
    assert_eq!(reader.scans(), 1);
}

#[test]
fn a_pin_sent_before_the_choice_answers_nothing_by_itself() {
    let s = pin_rig(false, |_| {});
    let (waiting, asked) = s.rig.ask_which(&Cancel::default());
    // The bus refuses to announce it; this one came past that.
    assert!(s.send(waiting.request, b"1234"));
    std::thread::sleep(10 * CANCEL_POLL);
    assert!(s.rig.desk.waiting(1000).is_some(), "it still waits");
    s.rig
        .desk
        .answer(1000, waiting.request, Err(NoGesture::Refused))
        .expect("a refusal needs no choice");
    assert!(matches!(asked.join().unwrap(), Err(NoGesture::Refused)));
    let lock = s.lock.check(1000, 1_000);
    assert!(lock.is_ok(), "and it counts no try");
}

#[test]
fn an_account_is_chosen_once_and_only_from_the_list_of_its_request() {
    let rig = Rig::new(true);
    let cancel = Cancel::default();
    let (waiting, asked) = rig.ask_which(&cancel);
    let choose = |uid, request, account| rig.desk.choose(uid, request, account);
    assert_eq!(
        choose(1000, waiting.request, 2),
        Err(ApiError::InvalidArgument)
    );
    assert_eq!(choose(1000, waiting.request + 1, 0), Err(ApiError::Denied));
    assert_eq!(choose(1001, waiting.request, 0), Err(ApiError::Denied));
    assert_eq!(choose(1000, waiting.request, 0), Ok(()));
    assert_eq!(choose(1000, waiting.request, 1), Err(ApiError::Denied));
    cancel.fire();
    assert!(matches!(asked.join().unwrap(), Err(NoGesture::Cancelled)));
    // A request with nothing to pick takes no choice.
    let (waiting, asked) = rig.ask(1000, "example.org", &Cancel::default());
    assert_eq!(
        choose(1000, waiting.request, 0),
        Err(ApiError::InvalidArgument)
    );
    rig.desk
        .answer(1000, waiting.request, Ok(Gesture::Match))
        .unwrap();
    assert!(asked.join().unwrap().is_ok());
}
