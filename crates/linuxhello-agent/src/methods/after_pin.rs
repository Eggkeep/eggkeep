//! After a start of the machine only the PIN counts (ADR-0029, amendment of 2026-12-28; #829).
//!
//! In plain words: a finger or the face stands in for the PIN, but only once the person has typed the
//! PIN since the machine started. The Agent keeps no flag about that: it asks the TPM, through the
//! provider, whether the user's unlock index was written since the start, because the TPM marks it as
//! unwritten at every start and only the PIN can write it first. No answer counts as "not typed"
//! (`without_an_answer_from_the_tpm_only_the_pin_is_accepted`).
//!
//! The provider answers one request at a time, and closing a window after a lock can take it some
//! seconds. A sensor therefore does not wait for the answer to start; its match waits for it to count.
//!
//! C4 component: `methodOrch` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use linuxhello_dbus::AuthMethod;

use crate::orchestrator::{Cancel, Method, MethodEnd};

/// How long an attempt waits for the TPM's answer before its sensors start without it. When the answer is
/// "not typed" within this time, no camera is switched on and the person is asked for the PIN alone.
pub const QUICK_ANSWER: Duration = Duration::from_millis(400);

/// The longest a match waits for the TPM's answer. No answer by then is "not typed".
const ANSWER_LIMIT: Duration = Duration::from_secs(10);

/// How often a waiting match looks at the cancel flag.
const POLL: Duration = Duration::from_millis(50);

/// The question of one attempt to the TPM, "was the PIN typed since the start?", and whether a sensor
/// matched after a yes.
pub struct PinTyped {
    /// The answer, once there is one.
    answer: Mutex<Option<bool>>,
    /// Wakes those who wait for it.
    told: Condvar,
    /// Whether a finger or a face of this attempt counted.
    matched: AtomicBool,
}

impl PinTyped {
    /// Asks `question` on a thread of its own. A question that panics is answered "not typed".
    pub fn ask(question: impl FnOnce() -> bool + Send + 'static) -> Arc<Self> {
        let asked = Arc::new(Self {
            answer: Mutex::new(None),
            told: Condvar::new(),
            matched: AtomicBool::new(false),
        });
        let put = Arc::clone(&asked);
        std::thread::spawn(move || {
            let answer =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(question)).unwrap_or(false);
            *put.answer.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
            put.told.notify_all();
        });
        asked
    }

    /// The answer, waited for at most `limit`; `None` when there is none yet.
    pub fn within(&self, limit: Duration) -> Option<bool> {
        let answer = self.answer.lock().unwrap_or_else(PoisonError::into_inner);
        *self
            .told
            .wait_timeout_while(answer, limit, |answer| answer.is_none())
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }

    /// Whether a match counts: waits for the answer until `cancel` or [`ANSWER_LIMIT`], and takes none
    /// as "not typed".
    fn lets_a_match_count(&self, cancel: &Cancel) -> bool {
        let until = Instant::now() + ANSWER_LIMIT;
        while !cancel.is_cancelled() && Instant::now() < until {
            if let Some(answer) = self.within(POLL) {
                return answer;
            }
        }
        false
    }

    /// Whether a finger or a face of this attempt matched and counted.
    pub fn matched(&self) -> bool {
        self.matched.load(Ordering::SeqCst)
    }
}

/// A finger or face method whose match counts only when the PIN was typed since the start.
pub struct AfterPin {
    /// The method.
    inner: Box<dyn Method>,
    /// The question to the TPM, shared by the sensors of one attempt.
    typed: Arc<PinTyped>,
}

impl AfterPin {
    /// `inner`, whose match waits for the answer of `typed`.
    pub fn new(inner: Box<dyn Method>, typed: Arc<PinTyped>) -> Self {
        Self { inner, typed }
    }

    /// What `end` of the sensor comes to: a match that does not count is no wrong finger or face, so it is
    /// "unavailable" and not a failure (`a_match_before_the_pin_is_no_wrong_finger`).
    fn judged(&self, end: MethodEnd, cancel: &Cancel) -> MethodEnd {
        if !matches!(end, MethodEnd::Success) {
            return end;
        }
        if self.typed.lets_a_match_count(cancel) {
            self.typed.matched.store(true, Ordering::SeqCst);
            MethodEnd::Success
        } else {
            MethodEnd::Unavailable
        }
    }
}

impl Method for AfterPin {
    fn kind(&self) -> AuthMethod {
        self.inner.kind()
    }

    fn available(&self) -> bool {
        self.inner.available()
    }

    fn run(&mut self, cancel: &Cancel) -> MethodEnd {
        let end = self.inner.run(cancel);
        self.judged(end, cancel)
    }

    fn run_ready(&mut self, cancel: &Cancel, ready: &dyn Fn()) -> MethodEnd {
        let end = self.inner.run_ready(cancel, ready);
        self.judged(end, cancel)
    }
}

/// The methods of an attempt when `question` tells whether the PIN was typed since the start: after a
/// quick "no" the PIN alone (`after_a_start_only_the_pin_is_accepted`), otherwise all of them, with the
/// sensors behind the answer. The question is not asked when no sensor would run.
pub fn after_the_pin(
    methods: Vec<Box<dyn Method>>,
    question: impl FnOnce() -> bool + Send + 'static,
) -> (Vec<Box<dyn Method>>, Option<Arc<PinTyped>>) {
    let is_pin = |method: &dyn Method| method.kind() == AuthMethod::Pin;
    if methods.iter().all(|method| is_pin(&**method)) {
        return (methods, None);
    }
    let typed = PinTyped::ask(question);
    let refused = typed.within(QUICK_ANSWER) == Some(false);
    let methods = methods
        .into_iter()
        .filter(|method| !refused || is_pin(&**method))
        .map(|method| {
            if is_pin(&*method) {
                method
            } else {
                Box::new(AfterPin::new(method, Arc::clone(&typed))) as Box<dyn Method>
            }
        })
        .collect();
    (methods, Some(typed))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A method that ends as told, at once.
    struct Ends(AuthMethod, fn() -> MethodEnd);

    impl Method for Ends {
        fn kind(&self) -> AuthMethod {
            self.0
        }
        fn available(&self) -> bool {
            true
        }
        fn run(&mut self, _: &Cancel) -> MethodEnd {
            (self.1)()
        }
    }

    fn all() -> Vec<Box<dyn Method>> {
        [AuthMethod::Pin, AuthMethod::Fingerprint, AuthMethod::Face]
            .map(|kind| Box::new(Ends(kind, || MethodEnd::Success)) as Box<dyn Method>)
            .into()
    }

    fn kinds(methods: &[Box<dyn Method>]) -> Vec<AuthMethod> {
        methods.iter().map(|method| method.kind()).collect()
    }

    #[test]
    fn after_a_start_only_the_pin_is_accepted() {
        let (methods, typed) = after_the_pin(all(), || false);
        assert_eq!(kinds(&methods), [AuthMethod::Pin]);
        assert!(!typed.unwrap().matched());
    }

    #[test]
    fn once_the_pin_was_typed_a_finger_and_a_face_count() {
        let (mut methods, typed) = after_the_pin(all(), || true);
        assert_eq!(methods.len(), 3);
        let typed = typed.unwrap();
        assert!(!typed.matched());
        assert_eq!(methods[1].run(&Cancel::default()), MethodEnd::Success);
        assert!(typed.matched());
    }

    #[test]
    fn a_match_waits_for_a_late_answer_and_a_no_refuses_it() {
        for (answer, end) in [(true, MethodEnd::Success), (false, MethodEnd::Unavailable)] {
            let (mut methods, typed) = after_the_pin(all(), move || {
                std::thread::sleep(QUICK_ANSWER + Duration::from_millis(300));
                answer
            });
            assert_eq!(methods.len(), 3, "the sensors start without the answer");
            assert_eq!(methods[2].run(&Cancel::default()), end);
            assert_eq!(typed.unwrap().matched(), answer);
        }
    }

    #[test]
    fn a_match_before_the_pin_is_no_wrong_finger() {
        let typed = PinTyped::ask(|| false);
        let mut finger = AfterPin::new(
            Box::new(Ends(AuthMethod::Fingerprint, || MethodEnd::Success)),
            typed,
        );
        assert_eq!(finger.run(&Cancel::default()), MethodEnd::Unavailable);
    }

    #[test]
    fn a_question_that_panics_is_answered_not_typed() {
        let (methods, _) = after_the_pin(all(), || panic!("the provider's client failed"));
        assert_eq!(kinds(&methods), [AuthMethod::Pin]);
    }

    #[test]
    fn a_cancelled_match_does_not_wait_for_the_answer() {
        let typed = PinTyped::ask(|| {
            std::thread::sleep(Duration::from_secs(3));
            true
        });
        let mut finger = AfterPin::new(
            Box::new(Ends(AuthMethod::Fingerprint, || MethodEnd::Success)),
            Arc::clone(&typed),
        );
        let cancel = Cancel::default();
        cancel.cancel();
        let started = Instant::now();
        assert_eq!(finger.run(&cancel), MethodEnd::Unavailable);
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(!typed.matched());
    }

    #[test]
    fn an_attempt_with_the_pin_alone_asks_the_tpm_nothing() {
        let pin = vec![Box::new(Ends(AuthMethod::Pin, || MethodEnd::Success)) as Box<dyn Method>];
        let (methods, typed) = after_the_pin(pin, || panic!("asked"));
        assert_eq!(methods.len(), 1);
        assert!(typed.is_none());
    }
}
