//! The question a settings page has for the prompt window: "what is your PIN?" (#876, a part of #874;
//! ADR-0034, amendment of 2026-12-29).
//!
//! In plain words: adding a finger on a settings page needs the PIN. The page runs inside a large program
//! that should not see it, so the small window that people know from passkeys asks instead. A change that
//! waits for a PIN takes a [`PageSeat`] at the [`Desk`]; [`Desk::ask_page`] then puts its question there, and
//! [`run_page_check`], on the thread of the change, opens the window, checks each PIN and closes the window
//! when the question ends, however it ends.
//!
//! A question has a number, and a number takes one PIN. After a wrong PIN the question goes on under a new
//! number, which tells the window that the PIN was wrong
//! (`a_wrong_pin_in_the_window_asks_again_and_counts`), and the audit log is told of it
//! (`each_wrong_pin_in_the_window_is_audited`). Only the PIN answers: no reader is started here
//! (`no_finger_answers_a_question_for_the_pin`).
//!
//! A person has one question at a time, a passkey's or a page's (`one_question_at_a_time_for_a_person`).
//! A change whose page sends the PIN itself, as every page did before, ends as it always did
//! (`a_change_that_nobody_asked_about_takes_the_pin_of_its_page`).

use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use linuxhello_dbus::{PromptReason, PromptResult};

use super::{Desk, WindowUnit, CANCEL_POLL, WINDOW_LOOK};
use crate::api::ApiError;
use crate::methods::pin::enrol::{failure, judge, may_try, Arrival, CheckJob, PinWait};
use crate::orchestrator::Cancel;
use crate::pinsocket::PinTarget;
use crate::state::Outcome;

#[cfg(test)]
mod tests;

/// How long the window asks for the PIN of a change, wrong tries included.
const QUESTION_LIMIT: Duration = Duration::from_secs(120);

/// What the window of a waiting question is told, and where its PIN goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// The number that a PIN or a refusal must name.
    pub request: u64,
    /// The code of what the PIN is for, chosen by the Agent.
    pub reason: &'static str,
    /// The prompt the PIN is announced for.
    pub target: PinTarget,
}

/// A change that waits for a PIN, and its question once the window was asked for.
pub(super) struct Page {
    /// The person whose PIN it is.
    uid: u32,
    /// The number of the seat, so that a seat that ends leaves a newer one alone.
    seat: u64,
    /// The number and the reason of the question; `None` as long as nobody asked for the window.
    question: Option<(u64, &'static str)>,
    /// Whether the person refused.
    refused: bool,
}

impl Page {
    /// The person it asks now, if it asks.
    pub(super) fn asks(&self) -> Option<u32> {
        self.question.map(|_| self.uid)
    }
}

impl Desk {
    /// Puts the question of the change that waits on `target` for the PIN of `uid` on the desk, with the code
    /// `reason`. The thread of the change opens the window.
    ///
    /// # Errors
    ///
    /// [`ApiError::InvalidArgument`] when no change of `uid` waits there for a PIN;
    /// [`ApiError::LimitReached`] while another question of `uid` waits, this one included.
    pub fn ask_page(
        &self,
        uid: u32,
        target: &PinTarget,
        reason: &'static str,
    ) -> Result<(), ApiError> {
        let mut waits = self.lock();
        let busy = waits.requests.contains_key(&uid)
            || waits.pages.values().any(|page| page.asks() == Some(uid));
        let page = waits
            .pages
            .get_mut(target)
            .filter(|page| page.uid == uid)
            .ok_or(ApiError::InvalidArgument)?;
        if busy {
            return Err(ApiError::LimitReached);
        }
        page.question = Some((self.next.fetch_add(1, Ordering::SeqCst), reason));
        Ok(())
    }

    /// The question of `uid` that waits, for the window.
    #[must_use]
    pub fn question(&self, uid: u32) -> Option<Question> {
        self.lock().pages.iter().find_map(|(target, page)| {
            let (request, reason) = page.question.filter(|_| page.uid == uid && !page.refused)?;
            Some(Question {
                request,
                reason,
                target: target.clone(),
            })
        })
    }

    /// Notes that the person refused question `request` of `uid`. The change then ends without an effect.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] when that question does not wait (any more).
    pub fn refuse_question(&self, uid: u32, request: u64) -> Result<(), ApiError> {
        self.lock()
            .pages
            .values_mut()
            .find(|page| {
                page.uid == uid && !page.refused && page.question.is_some_and(|(n, _)| n == request)
            })
            .map(|page| page.refused = true)
            .ok_or(ApiError::Denied)
    }
}

/// The place of one waiting change at the desk. Dropping it ends its question and its window, also when the
/// thread of the change panics.
pub struct PageSeat {
    /// The desk.
    desk: Arc<Desk>,
    /// Starts and stops the window.
    unit: Arc<dyn WindowUnit>,
    /// The person.
    uid: u32,
    /// The prompt of the change.
    target: PinTarget,
    /// The number of this seat.
    number: u64,
    /// Whether this seat has asked for the window.
    opened: bool,
    /// Called for each wrong PIN after which the window asks again.
    on_wrong_pin: Box<dyn Fn() + Send>,
}

impl PageSeat {
    /// Takes a place for the change of `uid` that waits for a PIN on `target`. Without it nobody can ask in
    /// the window for that change.
    pub fn take(desk: &Arc<Desk>, unit: &Arc<dyn WindowUnit>, uid: u32, target: PinTarget) -> Self {
        let number = desk.next.fetch_add(1, Ordering::SeqCst);
        let page = Page {
            uid,
            seat: number,
            question: None,
            refused: false,
        };
        desk.lock().pages.insert(target.clone(), page);
        Self {
            desk: Arc::clone(desk),
            unit: Arc::clone(unit),
            uid,
            target,
            number,
            opened: false,
            on_wrong_pin: Box::new(|| {}),
        }
    }

    /// The same seat, which calls `tell` for each wrong PIN after which the window asks again. The PIN that
    /// ends the change, because it locks the PIN, is not told: the end of the change says so.
    #[must_use]
    pub fn telling_of_wrong_pins(mut self, tell: impl Fn() + Send + 'static) -> Self {
        self.on_wrong_pin = Box::new(tell);
        self
    }

    /// Reads this seat's page; `None` when a newer seat has its place.
    fn with_page<T>(&self, read: impl FnOnce(&mut Page) -> T) -> Option<T> {
        self.desk
            .lock()
            .pages
            .get_mut(&self.target)
            .filter(|page| page.seat == self.number)
            .map(read)
    }

    /// Whether somebody asked for the window.
    fn asked(&self) -> bool {
        self.with_page(|page| page.question.is_some()) == Some(true)
    }

    /// Whether the person refused.
    fn refused(&self) -> bool {
        self.with_page(|page| page.refused) == Some(true)
    }

    /// Opens the window; `false` when systemd refused.
    fn open(&mut self) -> bool {
        // An older window of this person is stopped within the turn, so it is gone before this one starts.
        let _turn = self
            .desk
            .turn
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.opened = true;
        self.unit.start(self.uid)
    }

    /// Goes on with the question under a new number.
    fn ask_again(&self) {
        let number = self.desk.next.fetch_add(1, Ordering::SeqCst);
        self.with_page(|page| {
            if let Some((request, _)) = &mut page.question {
                *request = number;
            }
        });
    }
}

impl Drop for PageSeat {
    fn drop(&mut self) {
        let desk = &self.desk;
        // Within the turn, so that the next question of this person cannot lose its window to this stop.
        let _turn = self
            .opened
            .then(|| desk.turn.lock().unwrap_or_else(PoisonError::into_inner));
        {
            let pages = &mut desk.lock().pages;
            if pages
                .get(&self.target)
                .is_some_and(|page| page.seat == self.number)
            {
                pages.remove(&self.target);
            }
        }
        if self.opened {
            self.unit.stop(self.uid);
        }
    }
}

/// The outcome of a question that the person, or the end of the prompt, put an end to.
fn cancelled() -> Outcome {
    Outcome::new(PromptResult::Cancelled)
}

/// Waits for the PIN of a change and checks it. Until somebody asks for the window ([`Desk::ask_page`]) it
/// takes one PIN within `job.wait`, as `run_check` does. After that the window asks for at most
/// two minutes, and a wrong PIN, which counts like any other, is asked for again.
///
/// # Errors
///
/// How the change ends when no right PIN came: a lockout or a pause, for which no window opens; a refusal; a
/// closed prompt; a timeout; a wrong PIN that the page sent itself; and a failure without a reason when the
/// window did not open or ended without an answer.
pub fn run_page_check(
    job: &CheckJob<'_>,
    wait: &PinWait,
    cancel: &Cancel,
    seat: PageSeat,
) -> Result<(), Outcome> {
    check_within(job, wait, cancel, seat, QUESTION_LIMIT)
}

/// The work of [`run_page_check`], with the time the window may ask
/// (`the_window_asks_for_a_limited_time_wrong_pins_included`).
fn check_within(
    job: &CheckJob<'_>,
    wait: &PinWait,
    cancel: &Cancel,
    mut seat: PageSeat,
    limit: Duration,
) -> Result<(), Outcome> {
    may_try(job)?;
    let mut until = Instant::now() + job.wait;
    let mut looked = Instant::now();
    loop {
        if cancel.is_cancelled() || seat.refused() {
            return Err(cancelled());
        }
        if !seat.opened && seat.asked() {
            if let Some(retry_after) = job.verifier.held_back_for(job.subject) {
                return Err(Outcome {
                    retry_after,
                    ..Outcome::new(PromptResult::LockedOut)
                });
            }
            if !seat.open() {
                return Err(failure(PromptReason::None));
            }
            looked = Instant::now();
            until = looked + limit;
        }
        if Instant::now() >= until {
            return Err(failure(PromptReason::Timeout));
        }
        match wait.look(CANCEL_POLL) {
            Arrival::Pin(pin) => match judge(job, &pin) {
                // A refusal or a closed prompt that came while the PIN was checked wins over it.
                Ok(()) if cancel.is_cancelled() || seat.refused() => return Err(cancelled()),
                Ok(()) => return Ok(()),
                // Asked for counts, not open: the PIN may be faster than systemd's answer.
                Err(end) if seat.asked() && end == failure(PromptReason::NotRecognised) => {
                    (seat.on_wrong_pin)();
                    seat.ask_again();
                }
                Err(end) => return Err(end),
            },
            Arrival::Nothing => {
                if seat.opened && looked.elapsed() >= WINDOW_LOOK {
                    if seat.unit.ended(seat.uid) {
                        return Err(failure(PromptReason::None));
                    }
                    looked = Instant::now();
                }
            }
            Arrival::Gone => return Err(failure(PromptReason::None)),
        }
    }
}
