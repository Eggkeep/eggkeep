use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::Mutex;
use std::thread::JoinHandle;

use linuxhello_dbus::PromptId;
use zeroize::Zeroizing;

use super::*;
use crate::bus::ctap::Cancel as RequestCancel;
use crate::methods::pin::{PinInbox, PinVerifier, VerifyError};
use crate::passkey::window::WindowPresence;
use crate::passkey::{NoGesture, Presence};
use crate::pinlock::service::{Limits, PinLockService};
use crate::pinlock::store::PinLockFile;

const ALICE: u32 = 1000;
const RIGHT: &[u8] = b"246813";
const WRONG: &[u8] = b"000000";

/// A unit that records its calls.
struct FakeUnit {
    starts: bool,
    ended: AtomicBool,
    calls: Mutex<Vec<&'static str>>,
}

impl WindowUnit for FakeUnit {
    fn start(&self, _uid: u32) -> bool {
        self.calls.lock().unwrap().push("start");
        self.starts
    }

    fn stop(&self, _uid: u32) {
        self.calls.lock().unwrap().push("stop");
    }

    fn ended(&self, _uid: u32) -> bool {
        self.ended.load(Ordering::SeqCst)
    }
}

/// Knows one right PIN, counts how often it was asked, and may be paused.
struct OnePin {
    asked: AtomicU32,
    paused: bool,
    /// Runs while a PIN is being checked.
    during: Box<dyn Fn() + Send + Sync>,
}

impl PinVerifier for OnePin {
    fn available(&self, _uid: u32) -> bool {
        true
    }

    fn verify(&self, _uid: u32, pin: &[u8]) -> Result<bool, VerifyError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        (self.during)();
        Ok(pin == RIGHT)
    }

    fn held_back_for(&self, _uid: u32) -> Option<u32> {
        self.paused.then_some(7_200)
    }
}

/// A desk, a window, and a PIN lock that closes at the third wrong PIN.
struct Rig {
    desk: Arc<Desk>,
    unit: Arc<FakeUnit>,
    inbox: Arc<PinInbox>,
    lock: Arc<PinLockService>,
    verifier: Arc<OnePin>,
    _dir: tempfile::TempDir,
}

/// A change that waits for its PIN on a thread of its own.
struct Change {
    target: PinTarget,
    cancel: Cancel,
    ended: JoinHandle<Result<(), Outcome>>,
}

impl Rig {
    fn new() -> Self {
        Self::with(true, false, |_| {})
    }

    fn with(starts: bool, paused: bool, during: impl Fn(&Desk) + Send + Sync + 'static) -> Self {
        let dir = crate::private_tempdir();
        let me = rustix::process::getuid().as_raw();
        let limits = Limits {
            max_attempts: 3,
            lockout_secs: 600,
            max_lockout_secs: 86_400,
        };
        let file = PinLockFile::new(dir.path().join("pinlock.toml"), me);
        let desk = Arc::new(Desk::default());
        let seen = Arc::clone(&desk);
        Self {
            desk,
            unit: Arc::new(FakeUnit {
                starts,
                ended: AtomicBool::new(false),
                calls: Mutex::default(),
            }),
            inbox: Arc::default(),
            lock: Arc::new(PinLockService::start(file, limits)),
            verifier: Arc::new(OnePin {
                asked: AtomicU32::new(0),
                paused,
                during: Box::new(move || during(&seen)),
            }),
            _dir: dir,
        }
    }

    /// Starts a change of Alice on the prompt `name`.
    fn change(&self, name: &str) -> Change {
        self.change_within(name, QUESTION_LIMIT)
    }

    /// The same, where the window may ask for `limit`.
    fn change_within(&self, name: &str, limit: Duration) -> Change {
        let target = PinTarget {
            opener: ALICE,
            prompt: PromptId::derive("test", &ALICE.to_string(), name),
        };
        let wait = self.inbox.wait_for_prompt(target.clone()).expect("a wait");
        let unit = Arc::clone(&self.unit) as Arc<dyn WindowUnit>;
        let seat = PageSeat::take(&self.desk, &unit, ALICE, target.clone());
        let (lock, verifier) = (Arc::clone(&self.lock), Arc::clone(&self.verifier));
        let cancel = Cancel::default();
        let stop = cancel.clone();
        let ended = std::thread::spawn(move || {
            let job = CheckJob {
                subject: ALICE,
                wait: Duration::from_secs(60),
                lock: &lock,
                verifier: &*verifier,
                clock: || 1_000,
            };
            check_within(&job, &wait, &stop, seat, limit)
        });
        Change {
            target,
            cancel,
            ended,
        }
    }

    fn ask(&self, change: &Change) -> Result<(), ApiError> {
        self.desk.ask_page(ALICE, &change.target, "finger-add")
    }

    /// Asks for `change` in the window and returns once the window was started.
    fn asked(&self, change: &Change) -> Question {
        self.ask(change).expect("the question");
        eventually(|| self.calls().contains(&"start"));
        self.desk.question(ALICE).expect("a question")
    }

    fn send(&self, change: &Change, pin: &[u8]) {
        assert!(self
            .inbox
            .deliver_to(&change.target, Zeroizing::new(pin.to_vec())));
    }

    fn calls(&self) -> Vec<&'static str> {
        self.unit.calls.lock().unwrap().clone()
    }

    fn checks(&self) -> u32 {
        self.verifier.asked.load(Ordering::SeqCst)
    }
}

/// Waits until `met` says yes.
fn eventually(met: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !met() {
        assert!(Instant::now() < until, "it never happened");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn the_right_pin_in_the_window_lets_the_change_happen_and_closes_the_window() {
    let rig = Rig::new();
    let change = rig.change("a");
    let question = rig.asked(&change);
    assert_eq!(question.reason, "finger-add");
    assert_eq!(question.target, change.target);
    assert!(rig.desk.waiting_uids().contains(&ALICE));
    rig.send(&change, RIGHT);
    assert_eq!(change.ended.join().unwrap(), Ok(()));
    assert_eq!(rig.calls(), ["start", "stop"]);
    assert!(rig.desk.question(ALICE).is_none());
    assert!(rig.desk.waiting_uids().is_empty());
}

#[test]
fn a_wrong_pin_in_the_window_asks_again_and_counts() {
    let rig = Rig::new();
    let change = rig.change("a");
    let first = rig.asked(&change);
    rig.send(&change, WRONG);
    eventually(|| rig.desk.question(ALICE).expect("it still asks").request != first.request);
    let second = rig.desk.question(ALICE).unwrap();
    assert_eq!(second.reason, first.reason);
    // The old number is worth nothing any more.
    assert_eq!(
        rig.desk.refuse_question(ALICE, first.request),
        Err(ApiError::Denied)
    );
    rig.send(&change, WRONG);
    eventually(|| rig.desk.question(ALICE).expect("it still asks").request != second.request);
    // The third wrong PIN locks the PIN, and the window goes.
    rig.send(&change, WRONG);
    let end = change.ended.join().unwrap().unwrap_err();
    assert_eq!(
        (end.result, end.retry_after),
        (PromptResult::LockedOut, 600)
    );
    assert_eq!(rig.checks(), 3);
    assert_eq!(rig.calls(), ["start", "stop"], "one window for all tries");
    // A locked PIN opens no window.
    let locked = rig.change("b");
    let end = locked.ended.join().unwrap().unwrap_err();
    assert_eq!(end.result, PromptResult::LockedOut);
    assert_eq!(rig.calls().len(), 2);
}

#[test]
fn a_wrong_pin_that_is_faster_than_the_window_asks_again_too() {
    let rig = Rig::new();
    let change = rig.change("a");
    // Not waited for: the window may not have been started yet.
    rig.ask(&change).unwrap();
    let first = rig.desk.question(ALICE).unwrap();
    rig.send(&change, WRONG);
    eventually(|| rig.desk.question(ALICE).expect("it still asks").request != first.request);
    rig.send(&change, RIGHT);
    assert_eq!(change.ended.join().unwrap(), Ok(()));
}

#[test]
fn a_refused_question_changes_nothing() {
    let rig = Rig::new();
    let change = rig.change("a");
    let question = rig.asked(&change);
    assert_eq!(
        rig.desk.refuse_question(ALICE + 1, question.request),
        Err(ApiError::Denied),
        "nobody refuses for another person"
    );
    rig.desk.refuse_question(ALICE, question.request).unwrap();
    assert!(rig.desk.question(ALICE).is_none(), "it asks no more");
    assert_eq!(change.ended.join().unwrap(), Err(cancelled()));
    assert_eq!((rig.checks(), rig.calls()), (0, vec!["start", "stop"]));
}

#[test]
fn a_refusal_while_the_right_pin_is_checked_wins() {
    let rig = Rig::with(true, false, |desk| {
        let question = desk.question(ALICE).expect("a question");
        desk.refuse_question(ALICE, question.request).unwrap();
    });
    let change = rig.change("a");
    rig.asked(&change);
    rig.send(&change, RIGHT);
    assert_eq!(change.ended.join().unwrap(), Err(cancelled()));
}

#[test]
fn one_question_at_a_time_for_a_person() {
    let rig = Rig::new();
    let (first, second) = (rig.change("a"), rig.change("b"));
    rig.asked(&first);
    for change in [&first, &second] {
        assert_eq!(rig.ask(change), Err(ApiError::LimitReached));
    }
    // A passkey request does not take the window over, and is refused without a gesture.
    let unit = Arc::clone(&rig.unit) as Arc<dyn WindowUnit>;
    let presence = WindowPresence::new(Arc::clone(&rig.desk), unit, Arc::new(|_| true));
    let cancel = RequestCancel::default();
    assert!(matches!(
        presence.ask(ALICE, "example.org", &cancel),
        Err(NoGesture::Refused)
    ));
    assert!(rig.desk.question(ALICE).is_some());
    assert_eq!(rig.calls(), ["start"], "the window was left alone");
    rig.send(&first, RIGHT);
    assert_eq!(first.ended.join().unwrap(), Ok(()));
    // Now a passkey request waits, and the page is the one that must wait.
    let waiting = cancel.clone();
    let asked = std::thread::spawn(move || presence.ask(ALICE, "example.org", &waiting));
    eventually(|| rig.desk.waiting(ALICE).is_some());
    assert_eq!(rig.ask(&second), Err(ApiError::LimitReached));
    cancel.fire();
    assert!(asked.join().unwrap().is_err());
    // Its turn has come.
    rig.ask(&second).expect("the question");
    rig.send(&second, RIGHT);
    assert_eq!(second.ended.join().unwrap(), Ok(()));
}

#[test]
fn a_question_is_only_for_a_change_that_waits_for_the_pin_of_its_own_person() {
    let rig = Rig::new();
    let change = rig.change("a");
    let ask = |uid, target: &PinTarget| rig.desk.ask_page(uid, target, "finger-add");
    assert_eq!(
        ask(ALICE + 1, &change.target),
        Err(ApiError::InvalidArgument)
    );
    let other = PinTarget {
        opener: ALICE,
        prompt: PromptId::derive("test", "1000", "nothing waits here"),
    };
    assert_eq!(ask(ALICE, &other), Err(ApiError::InvalidArgument));
    rig.send(&change, RIGHT);
    assert_eq!(change.ended.join().unwrap(), Ok(()));
    assert_eq!(ask(ALICE, &change.target), Err(ApiError::InvalidArgument));
    assert!(rig.calls().is_empty());
}

#[test]
fn a_change_that_nobody_asked_about_takes_the_pin_of_its_page() {
    let rig = Rig::new();
    let change = rig.change("a");
    assert!(
        rig.desk.waiting_uids().is_empty(),
        "no window is listened to"
    );
    rig.send(&change, WRONG);
    assert_eq!(
        change.ended.join().unwrap(),
        Err(failure(PromptReason::NotRecognised)),
        "the page asks again, not the Agent"
    );
    assert!(rig.calls().is_empty());
}

#[test]
fn no_finger_answers_a_question_for_the_pin() {
    let rig = Rig::new();
    let change = rig.change("a");
    let question = rig.asked(&change);
    // A match reaches the desk only as the answer to a passkey request, and none waits.
    assert!(rig.desk.waiting(ALICE).is_none());
    assert!(rig
        .desk
        .answer(ALICE, question.request, Ok(super::super::Gesture::Match))
        .is_err());
    assert!(rig.desk.question(ALICE).is_some(), "it still asks");
    change.cancel.cancel();
    assert_eq!(change.ended.join().unwrap(), Err(cancelled()));
}

#[test]
fn a_paused_pin_opens_no_window_and_says_for_how_long() {
    let rig = Rig::with(true, true, |_| {});
    let change = rig.change("a");
    rig.ask(&change).unwrap();
    let end = change.ended.join().unwrap().unwrap_err();
    assert_eq!(
        (end.result, end.retry_after),
        (PromptResult::LockedOut, 7_200)
    );
    assert!(rig.calls().is_empty());
    assert!(rig.desk.question(ALICE).is_none());
}

#[test]
fn a_window_that_does_not_open_ends_the_change() {
    let rig = Rig::with(false, false, |_| {});
    let change = rig.change("a");
    rig.ask(&change).unwrap();
    assert_eq!(
        change.ended.join().unwrap(),
        Err(failure(PromptReason::None))
    );
    assert!(rig.desk.question(ALICE).is_none());
}

#[test]
fn a_window_that_ends_without_an_answer_ends_the_change() {
    let rig = Rig::new();
    let change = rig.change("a");
    rig.asked(&change);
    rig.unit.ended.store(true, Ordering::SeqCst);
    assert_eq!(
        change.ended.join().unwrap(),
        Err(failure(PromptReason::None))
    );
    assert_eq!(rig.checks(), 0);
}

#[test]
fn a_closed_page_closes_the_window() {
    let rig = Rig::new();
    let change = rig.change("a");
    rig.asked(&change);
    change.cancel.cancel();
    assert_eq!(change.ended.join().unwrap(), Err(cancelled()));
    assert_eq!(rig.calls(), ["start", "stop"]);
}

#[test]
fn the_window_asks_for_a_limited_time_wrong_pins_included() {
    assert_eq!(QUESTION_LIMIT, Duration::from_secs(120));
    let rig = Rig::new();
    let limit = Duration::from_millis(400);
    let change = rig.change_within("a", limit);
    let first = rig.asked(&change);
    let started = Instant::now();
    rig.send(&change, WRONG);
    eventually(|| {
        rig.desk
            .question(ALICE)
            .is_none_or(|q| q.request != first.request)
    });
    assert_eq!(
        change.ended.join().unwrap(),
        Err(failure(PromptReason::Timeout))
    );
    assert!(started.elapsed() < limit + Duration::from_secs(5));
    assert_eq!(rig.calls(), ["start", "stop"]);
}

#[test]
fn a_seat_that_ends_late_leaves_the_newer_one_alone() {
    let desk = Arc::new(Desk::default());
    let unit: Arc<dyn WindowUnit> = Arc::new(FakeUnit {
        starts: true,
        ended: AtomicBool::new(false),
        calls: Mutex::default(),
    });
    let target = PinTarget {
        opener: ALICE,
        prompt: PromptId::derive("test", "1000", "a"),
    };
    let old = PageSeat::take(&desk, &unit, ALICE, target.clone());
    let new = PageSeat::take(&desk, &unit, ALICE, target.clone());
    drop(old);
    desk.ask_page(ALICE, &target, "finger-add").unwrap();
    assert!(new.asked());
}
