//! The presence check that asks through the prompt window (#638, a part of #175; ADR-0020, point 4;
//! ADR-0034, points 2 and 3).
//!
//! In plain words: when a website asks for a passkey, a small window must ask the person to
//! confirm. This module keeps the one request of each user that waits for that window (the
//! [`Desk`]), and the presence check [`WindowPresence`] ties the two together: the window is started
//! for the request, the request takes one gesture, and the window is stopped when the request ends,
//! however it ends (`one_request_starts_the_window_takes_one_gesture_and_stops_it`,
//! `a_cancelled_request_stops_the_window_and_takes_no_gesture`). A window that ends without an
//! answer, for example in a crash, refuses the request
//! (`a_window_that_ends_without_an_answer_refuses_the_request`).
//!
//! Every request gets a number of its own, and a gesture names that number. A gesture that comes
//! twice, late, or for another user is refused (`a_second_gesture_for_one_request_is_refused`,
//! `a_gesture_for_an_ended_request_is_refused`, `a_gesture_for_another_users_request_is_refused`).
//! The gesture is a match on the Agent's own sensor check or a PIN that the TPM has yet to accept,
//! never the window's word, and there is none for a click.
//!
//! When several passkeys fit, the request first waits for the account the person picks
//! ([`Desk::choose`]). Until then the reader stays off, no method is offered and a gesture is
//! refused (`with_several_passkeys_nothing_is_signed_before_one_is_chosen`; ADR-0020, amendment of
//! 2026-12-23).
//!
//! The PIN comes over the PIN socket, as for a sign-in, for the prompt that [`pin_target`] names. It
//! is counted in the PIN lock before the TPM is asked, and one try is all a request gets. This
//! module does not find out whether the PIN is right: it hands on the stretched PIN with its counted
//! try as a [`TypedPin`], and the back end lets the key operation decide, which saves the TPM a
//! check of its own (#690; `a_pin_answers_the_request_with_the_stretched_pin_and_its_counted_try`).
//!
//! While every PIN on the computer is paused, because the TPM has counted half of its wrong tries (P-36), a
//! request takes no PIN and the window learns why; a finger still answers
//! (`a_passkey_request_takes_no_pin_while_it_is_paused`,
//! `a_finger_still_answers_a_passkey_request_while_the_pin_is_paused`). A pause that begins while the window is
//! open is caught when the PIN comes. Who has ended the pause with the account password types the PIN as always,
//! and a wrong one spends one of the same tries as at a sign-in.
//!
//! The fingerprint reader runs while the request waits, on a thread of its own, and a match answers
//! that request (`a_fingerprint_match_answers_the_waiting_request`). A finger names no request, unlike a PIN and a
//! picked account. So the reader takes a finger only once the window has read which request it shows
//! (`the_reader_waits_until_the_window_has_read_its_request`), and a request that takes the place of an older one gets
//! a new window: the old one would go on showing the older website
//! (`a_newer_request_gets_a_window_of_its_own`, review finding R-36). The reader stays off when the policy
//! forbids it and when a match would open nothing, because the unlock window of ADR-0029 is closed:
//! the person is then left with the PIN (`the_reader_stays_off_while_a_match_would_open_nothing`).
//! A reader that another program holds is not taken from it (`a_reader_in_use_leaves_the_pin`). A
//! face match never counts here (ADR-0020, point 1).
//!
//! Collaborators: `crate::bus::ctap` runs one request per user and cancels it; a [`WindowUnit`]
//! starts and stops the window, in production `crate::bus::systemd::SystemdWindow`. The
//! window reads its request and the methods that can answer it, refuses it and announces a PIN over
//! the bus (`GetPasskeyRequest`, `GetPasskeyAccounts`, `ChoosePasskeyAccount`,
//! `GetPasskeyNotices`, `GetPasskeyMethods`,
//! `RefusePasskeyRequest`, `ExpectPasskeyPin`). The Agent's `main` puts the parts together (#649).

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use linuxhello_dbus::{passkey_notice, PromptId};
use zeroize::Zeroizing;

use super::{Account, Gesture, NoGesture, Presence, TypedPin};
use crate::api::ApiError;
use crate::bus::ctap::Cancel;
use crate::methods::pin::{PinInbox, PinVerifier};
use crate::orchestrator::{Cancel as Stop, Method, MethodEnd};
use crate::pinlock::service::PinLockService;
use crate::pinsocket::PinTarget;
use crate::policy::Policy;

pub mod question;

#[cfg(test)]
mod tests;

/// How often a waiting request looks at its cancel token.
const CANCEL_POLL: Duration = Duration::from_millis(20);

/// How often a waiting request asks whether its window still runs.
const WINDOW_LOOK: Duration = Duration::from_secs(1);

/// How long a newer request waits for the window of an older one to go.
const STOP_LIMIT: Duration = Duration::from_secs(1);

/// How many touches that do not match a request allows; after them only the PIN is left.
const MAX_SCANS: u32 = 3;

/// How long the end of a request waits for the reader to be given back.
const READER_GRACE: Duration = Duration::from_secs(1);

/// Starts and stops the prompt window of one user.
pub trait WindowUnit: Send + Sync {
    /// Asks for the window of `uid`; `false` when it was refused. A window that already runs is not
    /// started again, and that is a success.
    fn start(&self, uid: u32) -> bool;

    /// Asks to end the window of `uid`. A window that is not there is not an error.
    fn stop(&self, uid: u32);

    /// Whether the window of `uid`, whose start was accepted, has ended. `true` only when that is
    /// certain; a unit that cannot tell says `false`, and the request then ends at its time limit.
    fn ended(&self, _uid: u32) -> bool {
        false
    }
}

/// What the fingerprint reader does for a request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reader {
    /// It does not run.
    #[default]
    Off,
    /// It is being started, or started again after a touch that did not match: a touch is lost.
    Starting,
    /// It waits for a finger.
    Ready,
}

/// What the window of a waiting request shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    /// The number a gesture for this request must name.
    pub request: u64,
    /// The website, as the request names it.
    pub rp_id: String,
    /// Whether the request takes a PIN.
    pub takes_pin: bool,
    /// What the fingerprint reader does for the request now.
    pub reader: Reader,
    /// The accounts the person must pick one of; empty when there is nothing to pick.
    pub accounts: Vec<Account>,
    /// The place in `accounts` of the one the person picked.
    pub chosen: Option<usize>,
    /// The codes of the notices the window shows (`linuxhello_dbus::passkey_notice`).
    pub notices: Vec<&'static str>,
}

impl Waiting {
    /// Whether a gesture counts now: nothing has to be picked, or an account was picked.
    #[must_use]
    pub fn takes_gesture(&self) -> bool {
        self.accounts.is_empty() || self.chosen.is_some()
    }

    /// Whether the PIN was paused for the person when the request came, so that none is taken (P-36).
    #[must_use]
    pub fn pin_paused(&self) -> bool {
        self.notices.contains(&passkey_notice::PIN_PAUSED)
    }
}

/// How a request ended, and the place of the account the person had picked for it.
type Ended = (Result<Gesture, NoGesture>, Option<usize>);

/// One waiting request and the way to its answer.
struct Entry {
    /// What the window shows.
    waiting: Waiting,
    /// Whether the window has read it ([`Desk::read`]).
    read: bool,
    /// Where the answer goes; dropped with the entry.
    answer: Sender<Ended>,
}

/// Everything that may wait for a window, behind one lock, so that a person has one question at a time.
#[derive(Default)]
struct Waits {
    /// The passkey request of each uid that has one.
    requests: HashMap<u32, Entry>,
    /// The changes on settings pages that wait for a PIN, by the prompt they run on.
    pages: HashMap<PinTarget, question::Page>,
}

/// What waits for a window: passkey requests, and the changes on settings pages that ask for the PIN there
/// ([`question`]). At most one question per user.
#[derive(Default)]
pub struct Desk {
    /// The requests and the changes.
    entries: Mutex<Waits>,
    /// The number of the next request or question; never used twice while the Agent runs.
    next: AtomicU64,
    /// Held while a window is started or stopped together with its entry, so that the end of one
    /// request cannot stop the window of the next (`a_newer_request_gets_a_window_of_its_own`).
    turn: Mutex<()>,
}

impl Desk {
    /// Everything that waits.
    fn lock(&self) -> MutexGuard<'_, Waits> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The users whose request or question waits: the only ones whose window the Agent listens to
    /// (`crate::promptpeer`).
    #[must_use]
    pub fn waiting_uids(&self) -> BTreeSet<u32> {
        let waits = self.lock();
        let asked = waits.pages.values().filter_map(question::Page::asks);
        waits.requests.keys().copied().chain(asked).collect()
    }

    /// What the window of `uid` must show, or `None` when no request waits.
    #[must_use]
    pub fn waiting(&self, uid: u32) -> Option<Waiting> {
        self.lock()
            .requests
            .get(&uid)
            .map(|entry| entry.waiting.clone())
    }

    /// What the window of `uid` must show, for the window itself: from now on it shows that request, so a finger may
    /// answer it.
    pub fn read(&self, uid: u32) -> Option<Waiting> {
        let mut waits = self.lock();
        let entry = waits.requests.get_mut(&uid)?;
        entry.read = true;
        Some(entry.waiting.clone())
    }

    /// Forgets that a window has read request `request` of `uid`, because that window is gone; `false` when the
    /// request does not wait any more.
    fn unread(&self, uid: u32, request: u64) -> bool {
        match self.lock().requests.get_mut(&uid) {
            Some(entry) if entry.waiting.request == request => {
                entry.read = false;
                true
            }
            _ => false,
        }
    }

    /// Ends the wait of request `request` of `uid` with `answer`: a gesture the Agent has checked,
    /// or the refusal of the person. A gesture before the account is picked leaves the request
    /// waiting.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] when that request does not wait (any more), or does not take a gesture
    /// yet.
    pub fn answer(
        &self,
        uid: u32,
        request: u64,
        answer: Result<Gesture, NoGesture>,
    ) -> Result<(), ApiError> {
        let entry = {
            let entries = &mut self.lock().requests;
            match entries.get(&uid) {
                Some(entry)
                    if entry.waiting.request == request
                        && (answer.is_err() || entry.waiting.takes_gesture()) =>
                {
                    entries.remove(&uid)
                }
                _ => None,
            }
        };
        let entry = entry.ok_or(ApiError::Denied)?;
        entry
            .answer
            .send((answer, entry.waiting.chosen))
            .map_err(|_| ApiError::Denied)
    }

    /// Notes that the person picked the account at place `account` for request `request` of `uid`.
    /// It counts once: who picked the wrong one refuses the request.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] when that request does not wait (any more), or an account was picked
    /// already; [`ApiError::InvalidArgument`] when there is no such account.
    pub fn choose(&self, uid: u32, request: u64, account: usize) -> Result<(), ApiError> {
        let mut waits = self.lock();
        let waiting = match waits.requests.get_mut(&uid) {
            Some(entry) if entry.waiting.request == request => &mut entry.waiting,
            _ => return Err(ApiError::Denied),
        };
        if waiting.chosen.is_some() {
            return Err(ApiError::Denied);
        }
        if account >= waiting.accounts.len() {
            return Err(ApiError::InvalidArgument);
        }
        waiting.chosen = Some(account);
        Ok(())
    }

    /// Whether request `request` of `uid` waits and a gesture for it counts now.
    fn takes_gesture(&self, uid: u32, request: u64) -> bool {
        self.lock()
            .requests
            .get(&uid)
            .is_some_and(|e| e.waiting.request == request && e.waiting.takes_gesture())
    }

    /// Whether a window has read request `request` of `uid`, which so is the one it shows.
    fn is_read(&self, uid: u32, request: u64) -> bool {
        self.lock()
            .requests
            .get(&uid)
            .is_some_and(|e| e.waiting.request == request && e.read)
    }

    /// Notes what the reader does for request `request` of `uid`; nothing when that request does
    /// not wait any more.
    fn set_reader(&self, uid: u32, request: u64, reader: Reader) {
        if let Some(entry) = self.lock().requests.get_mut(&uid) {
            if entry.waiting.request == request {
                entry.waiting.reader = reader;
            }
        }
    }

    /// Puts a request of `uid` for `rp_id` on the desk, in place of an older one, whose wait ends; the last value
    /// says whether there was one.
    /// `None` while a settings page asks the same person for the PIN: that window is theirs until it ends
    /// (`one_question_at_a_time_for_a_person`).
    fn put(
        &self,
        uid: u32,
        rp_id: &str,
        takes_pin: bool,
        accounts: &[Account],
        notices: &[&'static str],
    ) -> Option<(u64, Receiver<Ended>, bool)> {
        let mut waits = self.lock();
        if waits.pages.values().any(|page| page.asks() == Some(uid)) {
            return None;
        }
        let request = self.next.fetch_add(1, Ordering::SeqCst);
        let (answer, receiver) = channel();
        let waiting = Waiting {
            request,
            rp_id: rp_id.to_string(),
            takes_pin,
            reader: Reader::Off,
            accounts: accounts.to_vec(),
            chosen: None,
            notices: notices.to_vec(),
        };
        let entry = Entry {
            waiting,
            read: false,
            answer,
        };
        let older = waits.requests.insert(uid, entry).is_some();
        Some((request, receiver, older))
    }
}

/// Ends a request's stay on the desk and its window, also when its thread panics.
struct Seat<'a> {
    /// The presence check it belongs to.
    presence: &'a WindowPresence,
    /// Its user.
    uid: u32,
    /// Its number, once it is on the desk.
    request: Option<u64>,
}

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        let Some(request) = self.request else {
            return;
        };
        let desk = &self.presence.desk;
        let _turn = desk.turn.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let entries = &mut desk.lock().requests;
            match entries.get(&self.uid) {
                // A newer request has the window now.
                Some(entry) if entry.waiting.request != request => return,
                _ => entries.remove(&self.uid),
            };
        }
        self.presence.unit.stop(self.uid);
    }
}

/// The prompt a PIN for request `request` of `uid` is announced for. Its opener is the Agent's own
/// account: `ExpectPin` always names its caller there, so no user can announce a PIN for a passkey
/// request that way, not even with the right id
/// (`a_pin_announced_for_a_users_own_prompt_never_reaches_a_passkey_request`).
#[must_use]
pub fn pin_target(uid: u32, request: u64) -> PinTarget {
    PinTarget {
        opener: rustix::process::getuid().as_raw(),
        prompt: PromptId::derive("linuxhello-passkey", &uid.to_string(), &request.to_string()),
    }
}

/// What takes the PIN of a passkey request.
pub struct PinCheck {
    /// Where the PIN socket hands the PINs.
    pub inbox: Arc<PinInbox>,
    /// The per-user counter of wrong PINs, the one that sign-ins use.
    pub lock: Arc<PinLockService>,
    /// What stretches a PIN for its user.
    pub verifier: Arc<dyn PinVerifier>,
    /// The time in seconds since the Unix epoch.
    pub clock: fn() -> u64,
}

impl PinCheck {
    /// The gesture that `pin` is for `uid`, with its try reserved in the PIN lock: the TPM is asked
    /// only later, and settles it. A locked user, a paused PIN and a PIN that cannot be stretched refuse the
    /// request; in the last two cases the try goes back.
    fn take(&self, uid: u32, pin: &[u8]) -> Result<Gesture, NoGesture> {
        let now = (self.clock)();
        let attempt = self
            .lock
            .reserve_shared(uid, now)
            .map_err(|_| NoGesture::Refused)?;
        let pause_try = self
            .verifier
            .pause_try(uid)
            .map_err(|_| NoGesture::Refused)?;
        self.verifier
            .stretched(uid, pin)
            .map(|auth| Gesture::Pin(TypedPin::new(auth, attempt, now).with_pause_try(pause_try)))
            .map_err(|_| NoGesture::Refused)
    }
}

/// Whether `policy` lets a fingerprint answer a passkey request: its context `session` lists the
/// method. A policy that could not be read allows the PIN alone
/// (`the_policy_of_the_session_decides_whether_a_fingerprint_may_answer`).
#[must_use]
pub fn fingerprint_may_answer(policy: &Policy) -> bool {
    let rule = policy.methods_for("session");
    rule.methods.iter().any(|method| method == "fingerprint")
}

/// Answers a question about a user.
pub type Ask = Arc<dyn Fn(u32) -> bool + Send + Sync>;

/// Makes the fingerprint method of a user; `None` for a user without an account name.
pub type Scanner = Arc<dyn Fn(u32) -> Option<Box<dyn Method>> + Send + Sync>;

/// What runs the fingerprint reader for a passkey request.
#[derive(Clone)]
pub struct SensorCheck {
    /// Whether the user's merged policy allows a fingerprint in the context `session`.
    allowed: Ask,
    /// Whether a match would open the user's root key now (`TpmKeys::match_opens`).
    opens: Ask,
    /// Makes the method that scans.
    scanner: Scanner,
    /// Held while a scan runs, so that a newer request starts its scan only when the older one has
    /// given the reader back (`a_newer_request_waits_until_the_reader_is_free`).
    reader: Arc<Mutex<()>>,
}

impl SensorCheck {
    /// A check that scans with `scanner` for the users that `allowed` and `opens` say yes to.
    pub fn new(allowed: Ask, opens: Ask, scanner: Scanner) -> Self {
        Self {
            allowed,
            opens,
            scanner,
            reader: Arc::default(),
        }
    }

    /// Runs the reader for request `request` of `uid` on a thread of its own. The scan ends with
    /// the returned guard.
    fn start(&self, desk: &Arc<Desk>, uid: u32, request: u64) -> Scanning {
        let stop = Stop::default();
        let (over, ended) = channel();
        let (check, desk, flag) = (self.clone(), Arc::clone(desk), stop.clone());
        std::thread::spawn(move || {
            // Dropped when the thread ends, also by a panic.
            let _over = over;
            let reader = |reader| desk.set_reader(uid, request, reader);
            let shown = || desk.is_read(uid, request);
            if check.scan(uid, &flag, &reader, &shown) {
                // Refused when the request has ended meanwhile.
                let _ = desk.answer(uid, request, Ok(Gesture::Match));
            }
        });
        Scanning { stop, ended }
    }

    /// Whether a finger of `uid` matched before `stop` was set. The reader is free again when this
    /// returns. `says` hears what the reader does: the window shows that it starts, because asking
    /// the TPM and opening the reader can take a second or more
    /// (`the_window_learns_that_the_reader_is_starting`). No finger is taken before `shown` says that
    /// the window shows the request; everything slow is done before that, so that a person waits for the
    /// slower of the two and not for both.
    fn scan(&self, uid: u32, stop: &Stop, says: &dyn Fn(Reader), shown: &dyn Fn() -> bool) -> bool {
        if !(self.allowed)(uid) {
            return false;
        }
        let _reader = loop {
            if stop.is_cancelled() {
                return false;
            }
            match self.reader.try_lock() {
                Ok(guard) => break guard,
                Err(TryLockError::Poisoned(poisoned)) => break poisoned.into_inner(),
                Err(TryLockError::WouldBlock) => std::thread::sleep(CANCEL_POLL),
            }
        };
        let Some(mut method) = (self.scanner)(uid) else {
            return false;
        };
        // Without a reader or a finger nothing is announced
        // (`without_a_usable_reader_nothing_is_announced`).
        if !method.available() {
            return false;
        }
        says(Reader::Starting);
        let _stopped = Stopped(says);
        // Asked after the reader, so that the answer is fresh; the TPM judges the match itself as well.
        if !(self.opens)(uid) {
            return false;
        }
        while !shown() {
            if stop.is_cancelled() {
                return false;
            }
            std::thread::sleep(CANCEL_POLL);
        }
        Self::touches(&mut *method, stop, says)
    }

    /// Scans until a finger matches, for at most [`MAX_SCANS`] touches that do not. A reader that
    /// cannot be used ends it.
    fn touches(method: &mut dyn Method, stop: &Stop, says: &dyn Fn(Reader)) -> bool {
        for _ in 0..MAX_SCANS {
            if stop.is_cancelled() {
                return false;
            }
            says(Reader::Starting);
            match method.run_ready(stop, &|| says(Reader::Ready)) {
                MethodEnd::Success => return true,
                MethodEnd::Failure(_) => {}
                MethodEnd::Unavailable | MethodEnd::Cancelled | MethodEnd::LockedOut(_) => {
                    return false
                }
            }
        }
        false
    }
}

/// Says that the reader has stopped when it is dropped, also when the scan panics.
struct Stopped<'a>(&'a dyn Fn(Reader));

impl Drop for Stopped<'_> {
    fn drop(&mut self) {
        (self.0)(Reader::Off);
    }
}

/// A running scan. Dropping it stops the scan and waits at most [`READER_GRACE`] for the reader
/// (`the_reader_is_given_back_when_the_request_ends`).
struct Scanning {
    /// Tells the scan to stop.
    stop: Stop,
    /// Closed when the scan's thread has ended.
    ended: Receiver<()>,
}

impl Drop for Scanning {
    fn drop(&mut self) {
        self.stop.cancel();
        let _ = self.ended.recv_timeout(READER_GRACE);
    }
}

/// Whether a user has a PIN, so that a gesture can verify them.
pub type HasPin = Arc<dyn Fn(u32) -> bool + Send + Sync>;

/// The presence check that asks through the prompt window.
pub struct WindowPresence {
    /// The waiting requests.
    desk: Arc<Desk>,
    /// Starts and stops the window.
    unit: Arc<dyn WindowUnit>,
    /// Who has a PIN.
    has_pin: HasPin,
    /// What checks a PIN; without it a request takes none.
    pin: Option<PinCheck>,
    /// What runs the fingerprint reader; without it a request takes no match.
    sensor: Option<SensorCheck>,
}

impl WindowPresence {
    /// A presence check that keeps its requests on `desk` and shows them through `unit`.
    pub fn new(desk: Arc<Desk>, unit: Arc<dyn WindowUnit>, has_pin: HasPin) -> Self {
        Self {
            desk,
            unit,
            has_pin,
            pin: None,
            sensor: None,
        }
    }

    /// The same check, also taking a PIN.
    #[must_use]
    pub fn with_pin(self, pin: PinCheck) -> Self {
        Self {
            pin: Some(pin),
            ..self
        }
    }

    /// The same check, also taking a fingerprint match.
    #[must_use]
    pub fn with_sensor(self, sensor: SensorCheck) -> Self {
        Self {
            sensor: Some(sensor),
            ..self
        }
    }
}

impl Presence for WindowPresence {
    /// Only for a user with a PIN: it is the one gesture every machine can take
    /// (`the_key_offers_verification_only_to_a_user_with_a_pin`).
    fn can_verify(&self, uid: u32) -> bool {
        (self.has_pin)(uid)
    }

    fn ask(&self, uid: u32, rp_id: &str, cancel: &Cancel) -> Result<Gesture, NoGesture> {
        self.wait(uid, rp_id, &[], &[], cancel).0
    }

    fn ask_noting(
        &self,
        uid: u32,
        rp_id: &str,
        notices: &[&'static str],
        cancel: &Cancel,
    ) -> Result<Gesture, NoGesture> {
        self.wait(uid, rp_id, &[], notices, cancel).0
    }

    fn ask_which(
        &self,
        uid: u32,
        rp_id: &str,
        accounts: &[Account],
        cancel: &Cancel,
    ) -> Result<(Gesture, usize), NoGesture> {
        let (answer, chosen) = self.wait(uid, rp_id, accounts, &[], cancel);
        // Without a picked account there is no gesture (`Desk::answer`).
        Ok((answer?, chosen.ok_or(NoGesture::Refused)?))
    }
}

impl WindowPresence {
    /// Starts the window of request `request` of `uid` once the window of the older request is gone, or after
    /// [`STOP_LIMIT`]: systemd starts no second one before that. The turn is not held meanwhile, so that a window
    /// that is slow to go holds up nobody else (`a_window_that_is_slow_to_go_holds_up_no_other_user`). `false` when
    /// the start was refused. A request that has ended meanwhile starts nothing, and its wait then says so.
    fn start_after_older(&self, uid: u32, request: u64, cancel: &Cancel) -> bool {
        let until = Instant::now() + STOP_LIMIT;
        while !self.unit.ended(uid) && Instant::now() < until && !cancel.is_fired() {
            std::thread::sleep(CANCEL_POLL);
        }
        let turn = &self.desk.turn;
        let _turn = turn.lock().unwrap_or_else(PoisonError::into_inner);
        // The older window may have read this request just before it went.
        cancel.is_fired() || !self.desk.unread(uid, request) || self.unit.start(uid)
    }

    /// Lets a request wait for its window, for the account the person picks from `accounts` when
    /// there are any, and then for one gesture. The window shows `notices` meanwhile.
    fn wait(
        &self,
        uid: u32,
        rp_id: &str,
        accounts: &[Account],
        notices: &[&'static str],
        cancel: &Cancel,
    ) -> Ended {
        // Asked before the turn is taken, because the provider may be slow to answer.
        let paused = self
            .pin
            .as_ref()
            .is_some_and(|pin| pin.verifier.held_back_for(uid).is_some());
        let mut notices = notices.to_vec();
        if paused {
            notices.push(passkey_notice::PIN_PAUSED);
        }
        // Declared before the turn is taken, so that it is dropped after the turn is given back, also
        // when starting the window panics (`a_unit_that_panics_leaves_no_request_waiting`).
        let mut seat = Seat {
            presence: self,
            uid,
            request: None,
        };
        let (request, receiver, pins, started) = {
            let _turn = self
                .desk
                .turn
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            // Looked at within the turn: a request cancelled while it waited for its turn must not
            // take the place of the one that came after it.
            if cancel.is_fired() {
                return (Err(NoGesture::Cancelled), None);
            }
            let pin = self.pin.as_ref().filter(|_| !paused);
            let put = self.desk.put(uid, rp_id, pin.is_some(), accounts, &notices);
            let Some((request, receiver, older)) = put else {
                return (Err(NoGesture::Refused), None);
            };
            seat.request = Some(request);
            // Before the window starts, so that no PIN it sends can come too early.
            let pins = pin.and_then(|pin| pin.inbox.expect_for(pin_target(uid, request)));
            // The window of an older request goes on showing that request, so it is ended.
            let started = if older {
                self.unit.stop(uid);
                None
            } else {
                Some(self.unit.start(uid))
            };
            (request, receiver, pins, started)
        };
        let started = started.unwrap_or_else(|| self.start_after_older(uid, request, cancel));
        if !started {
            return (Err(NoGesture::Refused), None);
        }
        // Dropped before the seat, so the reader is free before the window goes.
        let mut _scanning = None;
        let mut taking = false;
        let mut looked = Instant::now();
        loop {
            // The reader is made ready at once, or as soon as the account is picked.
            if !taking && self.desk.takes_gesture(uid, request) {
                taking = true;
                _scanning = self
                    .sensor
                    .as_ref()
                    .map(|sensor| sensor.start(&self.desk, uid, request));
            }
            let answer = receiver.recv_timeout(CANCEL_POLL);
            // First, so that a gesture that comes together with the cancel is not used.
            if cancel.is_fired() {
                return (Err(NoGesture::Cancelled), None);
            }
            match answer {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Timeout) => {
                    let pin: Option<Zeroizing<Vec<u8>>> =
                        pins.as_ref().and_then(|(_, pins)| pins.try_recv().ok());
                    if let (Some(check), Some(pin)) = (&self.pin, pin) {
                        // Through the desk, so that a refusal or a cancel that came while the PIN
                        // was stretched wins over the PIN.
                        let _ = self.desk.answer(uid, request, check.take(uid, &pin));
                    } else if looked.elapsed() >= WINDOW_LOOK {
                        if self.unit.ended(uid) {
                            // Through the desk as well: an answer that came before this one counts
                            // (`an_answer_that_came_before_the_window_ended_counts`).
                            let _ = self.desk.answer(uid, request, Err(NoGesture::Refused));
                        }
                        looked = Instant::now();
                    }
                }
                // A newer request took the place.
                Err(RecvTimeoutError::Disconnected) => return (Err(NoGesture::Cancelled), None),
            }
        }
    }
}
