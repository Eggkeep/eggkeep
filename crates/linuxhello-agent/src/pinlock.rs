//! The per-user counter of failed PIN attempts.
//!
//! The TPM keeps one failed-tries counter for the whole machine, so one user's wrong PINs
//! could lock every other user out. This counter is the Agent's own: it counts per uid and
//! refuses a uid that is locked before the attempt would reach the TPM. It never touches
//! the TPM's dictionary-attack parameters and imports nothing from a TPM crate.
//!
//! The counter has no clock and does no I/O: the caller passes the time in whole seconds,
//! and the state leaves and enters as plain [`Record`]s (the file that holds them is in
//! [`store`]). Only [`PinLock::record_pin_success`] resets a counter; a face or fingerprint
//! success never does, so someone at the keyboard cannot guess PINs between the owner's
//! biometric unlocks.
//!
//! An attempt is counted *before* the TPM is asked ([`PinLock::reserve`]) and the count is taken
//! back when the PIN turns out right or could not be checked at all. The TPM counts a wrong PIN the
//! moment it sees it, so a user who holds many prompts cannot get more tries in flight than the
//! limit allows: the tries that are running are already counted (review finding R-02, #345,
//! `at_most_the_limit_of_attempts_are_in_flight`).
//!
//! Security property: `one_users_failed_pins_cannot_lock_out_another_user` (P-14).
//!
//! C4 component: `pinManager` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

pub mod service;
pub mod store;

use std::collections::BTreeMap;

/// The lengths of the first lockouts, in seconds, when the first one is the default: 3, 5, 10 and 15 minutes.
/// Whoever mistypes waits little, whoever goes on guessing soon waits long (the maintainer's decision, #791).
const STEPS: [u64; 4] = [3 * 60, 5 * 60, 10 * 60, 15 * 60];

/// Wrong PINs that start the next lockout after a first one, until a correct PIN; never more than the limit.
const TRIES_AFTER_A_LOCKOUT: u32 = 3;

/// Wrong PINs that one person may still type while every PIN on the computer is paused, after the account
/// password ended the pause for them (ADR-0027, amendment of 2026-12-28, second part).
const TRIES_OF_A_PAUSE: u32 = 3;

/// One uid's saved state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// The user the record belongs to.
    pub uid: u32,
    /// Wrong PINs counted since the last lockout started or the last correct PIN.
    pub failures: u32,
    /// How many lockouts this uid has had since its last correct PIN.
    pub lockouts: u32,
    /// The time, in seconds, before which the uid is refused.
    pub locked_until: u64,
    /// Whether the account password has ended a lockout early since the last correct PIN: it does so once
    /// (ADR-0027, amendment of 2026-12-27, second part).
    pub ended_early: bool,
    /// The wrong PINs since the pause of every PIN was ended for this uid, the running tries included; `None`
    /// while it was not ended. A correct PIN keeps it
    /// (`a_right_pin_does_not_give_the_early_end_of_a_pause_back`); only [`PinLock::pause_over`] clears it.
    pub pause_tries: Option<u32>,
    /// The wrong PINs that the person has not seen yet (ADR-0024, amendment of 2026-12-29). A correct PIN keeps
    /// it (`wrong_pins_are_told_after_a_right_one`), and it decides nothing about the lock.
    pub wrong: Option<WrongPins>,
}

/// How many wrong PINs were typed for a person, and when: a number and two times, never what was typed
/// (`the_record_holds_no_pin`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WrongPins {
    /// How many.
    pub number: u32,
    /// When the first was typed, in seconds since the Unix epoch.
    pub first: u64,
    /// When the last was typed.
    pub last: u64,
    /// How many of them a notification has told the person about.
    pub told: u32,
}

/// From how many wrong PINs on the person hears of them, so that a slip of their own is not reported.
pub const WRONG_PINS_WORTH_TELLING: u32 = 3;

/// How long wrong PINs that nobody looked at are kept: 30 days.
const WRONG_PINS_KEPT: u64 = 30 * 24 * 60 * 60;

impl WrongPins {
    /// These and one more at time `now`; one that starts anew when they are older than [`WRONG_PINS_KEPT`].
    fn with_one_more(earlier: Option<Self>, now: u64) -> Self {
        match earlier.filter(|wrong| !wrong.too_old(now)) {
            Some(wrong) => Self {
                number: wrong.number.saturating_add(1),
                last: now.max(wrong.first),
                ..wrong
            },
            None => Self {
                number: 1,
                first: now,
                last: now,
                told: 0,
            },
        }
    }

    /// Whether the last of them is so long ago at time `now` that they are forgotten.
    fn too_old(&self, now: u64) -> bool {
        now.saturating_sub(self.last) >= WRONG_PINS_KEPT
    }

    /// Whether enough of them are new for a notification.
    #[must_use]
    pub fn untold(&self) -> bool {
        self.number - self.told.min(self.number) >= WRONG_PINS_WORTH_TELLING
    }
}

impl Record {
    /// The record of a uid about which nothing is known yet.
    const fn fresh(uid: u32) -> Self {
        Self {
            uid,
            failures: 0,
            lockouts: 0,
            locked_until: 0,
            ended_early: false,
            pause_tries: None,
            wrong: None,
        }
    }
}

/// The pause of every PIN on the computer, as the TPM's count has it now (ADR-0024, amendment of 2026-12-28).
/// The caller works it out, because this module asks no TPM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pause {
    /// No PIN is paused, or nobody can say.
    Off,
    /// The TPM has counted half of its tries: a person can end the pause for themselves.
    On,
    /// The TPM is one try before its limit, or at it: no PIN is checked for anybody, and nothing here can
    /// change that (`the_last_try_before_the_limit_is_kept_after_an_early_end`).
    Final,
}

/// What can be done before its time about the lockout of a uid ([`PinLock::early_end`]) or about the pause of
/// every PIN ([`PinLock::early_end_of_pause`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EarlyEnd {
    /// It can be ended.
    Possible,
    /// Nothing holds this uid back.
    NotLocked,
    /// It was ended early once already, and what gives that back has not happened since.
    UsedUp,
}

impl EarlyEnd {
    /// What one password can do about two things that hold a uid back: it is possible when either can be ended,
    /// and used up only when nothing is left that it could end.
    #[must_use]
    pub fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::Possible, _) | (_, Self::Possible) => Self::Possible,
            (Self::UsedUp, _) | (_, Self::UsedUp) => Self::UsedUp,
            (Self::NotLocked, Self::NotLocked) => Self::NotLocked,
        }
    }
}

/// Why the counter refused a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PinLockError {
    /// The uid is locked; it may try again after this many seconds.
    Locked {
        /// Seconds until the lockout ends.
        retry_after_secs: u64,
    },
    /// Saved records that cannot be trusted: one uid twice, or a file that cannot be read. The
    /// caller refuses the attempt; it does not start from an empty counter.
    BadRecords,
    /// Every try the limit allows is already running: another would be one too many for the TPM.
    /// The caller treats it as "no answer", not as a wrong PIN.
    Busy,
}

/// The per-uid counter of failed PIN attempts. Nothing is shared between uids.
#[derive(Clone, Debug)]
pub struct PinLock {
    /// Wrong PINs that start a lockout; at least 1.
    max_attempts: u32,
    /// The length of the first lockout, in seconds.
    lockout_secs: u64,
    /// The longest a lockout can be, in seconds.
    max_lockout_secs: u64,
    /// The state of every uid that has one, by uid.
    records: BTreeMap<u32, Record>,
}

impl PinLock {
    /// A counter where `max_attempts` wrong PINs start a lockout of `lockout_secs`. After it three
    /// are enough for the next one. The default of 3 minutes grows to 5, 10 and 15 and then doubles;
    /// any other length doubles from the start. No lockout is longer than `max_lockout_secs`.
    /// `max_attempts` of 0 behaves as 1.
    pub fn new(max_attempts: u32, lockout_secs: u64, max_lockout_secs: u64) -> Self {
        Self {
            max_attempts: max_attempts.max(1),
            lockout_secs,
            max_lockout_secs,
            records: BTreeMap::new(),
        }
    }

    /// Rebuilds the counter from saved records at time `now`. A record whose `failures` is at or
    /// above the limit (an administrator lowered the limit, or the TPM's cap applies now and did not
    /// when it was saved, or tries were running when the Agent stopped) is not a damaged file: that
    /// user has used up their tries and is locked from `now` for the first lockout of this limit,
    /// and nobody else is touched (`a_lowered_limit_locks_only_the_users_who_passed_it`, R-13).
    ///
    /// # Errors
    ///
    /// [`PinLockError::BadRecords`] for a uid that appears twice.
    pub fn restore(
        max_attempts: u32,
        lockout_secs: u64,
        max_lockout_secs: u64,
        now: u64,
        records: Vec<Record>,
    ) -> Result<Self, PinLockError> {
        let mut lock = Self::new(max_attempts, lockout_secs, max_lockout_secs);
        for mut record in records {
            if record.failures >= lock.limit_of(&record) {
                lock.start_lockout(&mut record, now);
            }
            if lock.records.insert(record.uid, record).is_some() {
                return Err(PinLockError::BadRecords);
            }
        }
        Ok(lock)
    }

    /// Lowers the limit to `max_attempts` at time `now`, when it is lower than the present one: a
    /// user whose count has reached the new limit is locked, as after a restart with the new limit
    /// (`a_lowered_limit_locks_only_the_users_who_passed_it`).
    pub fn lower_limit(&mut self, max_attempts: u32, now: u64) {
        let max_attempts = max_attempts.max(1);
        if max_attempts >= self.max_attempts {
            return;
        }
        self.max_attempts = max_attempts;
        let over: Vec<u32> = self
            .records
            .values()
            .filter(|r| r.failures >= self.limit_of(r))
            .map(|r| r.uid)
            .collect();
        for uid in over {
            if let Some(mut record) = self.records.remove(&uid) {
                self.start_lockout(&mut record, now);
                self.records.insert(uid, record);
            }
        }
    }

    /// The limit now: the wrong PINs that start a lockout.
    pub fn max_attempts(&self) -> u32 {
        self.max_attempts
    }

    /// The wrong PINs that start the next lockout of `record`: fewer once it had one
    /// (`after_a_lockout_three_wrong_pins_start_the_next`).
    fn limit_of(&self, record: &Record) -> u32 {
        if record.lockouts == 0 {
            self.max_attempts
        } else {
            self.max_attempts.min(TRIES_AFTER_A_LOCKOUT)
        }
    }

    /// The length of the lockout number `count` (from 1) in seconds.
    fn length_of(&self, count: u32) -> u64 {
        let last = STEPS.len() - 1;
        let index = usize::try_from(count.saturating_sub(1)).unwrap_or(usize::MAX);
        let (start, doublings) = if self.lockout_secs == STEPS[0] {
            (STEPS[index.min(last)], index.saturating_sub(last))
        } else {
            (self.lockout_secs, index)
        };
        start
            .saturating_mul(1_u64 << doublings.min(32))
            .min(self.max_lockout_secs)
    }

    /// Starts the next lockout of `record` at `now`; returns its length in seconds.
    fn start_lockout(&self, record: &mut Record, now: u64) -> u64 {
        record.lockouts = record.lockouts.saturating_add(1);
        record.failures = 0;
        let length = self.length_of(record.lockouts);
        record.locked_until = now.saturating_add(length);
        length
    }

    /// Reserves one try for `uid` at time `now`, before the TPM is asked: it is counted as a wrong
    /// PIN at once and saved, so that a crash between the TPM's answer and the write cannot lose
    /// it. [`PinLock::settle_failed`] confirms it, [`PinLock::record_pin_success`] and
    /// [`PinLock::give_back`] take it back.
    ///
    /// # Errors
    ///
    /// [`PinLockError::Locked`] while the uid is locked; [`PinLockError::Busy`] when the tries that
    /// are running already use up the limit.
    pub fn reserve(&mut self, uid: u32, now: u64) -> Result<(), PinLockError> {
        self.check(uid, now)?;
        let mut record = self
            .records
            .get(&uid)
            .cloned()
            .unwrap_or(Record::fresh(uid));
        if record.failures >= self.limit_of(&record) {
            return Err(PinLockError::Busy);
        }
        record.failures += 1;
        self.records.insert(uid, record);
        Ok(())
    }

    /// A reserved try turned out wrong at time `now`: it is already counted, so this only starts the
    /// lockout when the count has reached the limit. Returns the lockout in seconds, or 0. A user
    /// whose record is gone (a correct PIN in between) or who is locked is not counted again.
    pub fn settle_failed(&mut self, uid: u32, now: u64) -> u64 {
        let Some(mut record) = self.records.remove(&uid) else {
            return 0;
        };
        record.wrong = Some(WrongPins::with_one_more(record.wrong, now));
        let length = if now < record.locked_until || record.failures < self.limit_of(&record) {
            0
        } else {
            self.start_lockout(&mut record, now)
        };
        self.records.insert(uid, record);
        length
    }

    /// Takes back a reserved try that never got an answer from the TPM (the verifier was
    /// unavailable, or the prompt was closed): nothing was counted by the TPM, so nothing stays
    /// counted here.
    pub fn give_back(&mut self, uid: u32) {
        let Some(record) = self.records.get_mut(&uid) else {
            return;
        };
        record.failures = record.failures.saturating_sub(1);
        self.forget_if_empty(uid);
    }

    /// Removes the record of `uid` when it says nothing.
    fn forget_if_empty(&mut self, uid: u32) {
        if self.records.get(&uid).is_some_and(|record| {
            record.failures == 0
                && record.lockouts == 0
                && record.locked_until == 0
                && record.pause_tries.is_none()
                && record.wrong.is_none()
        }) {
            self.records.remove(&uid);
        }
    }

    /// Whether `uid` may try a PIN at time `now`.
    ///
    /// # Errors
    ///
    /// [`PinLockError::Locked`] while the uid is locked, with the seconds left.
    pub fn check(&self, uid: u32, now: u64) -> Result<(), PinLockError> {
        match self.records.get(&uid) {
            Some(record) if now < record.locked_until => Err(PinLockError::Locked {
                retry_after_secs: record.locked_until - now,
            }),
            _ => Ok(()),
        }
    }

    /// Counts one wrong PIN for `uid` at time `now`. Returns the lockout in seconds that
    /// this failure started, or 0. A uid that is still locked is not counted: its attempt
    /// never reached the TPM.
    pub fn record_failure(&mut self, uid: u32, now: u64) -> u64 {
        let mut record = self
            .records
            .get(&uid)
            .cloned()
            .unwrap_or(Record::fresh(uid));
        if now < record.locked_until {
            return 0;
        }
        record.failures += 1;
        record.wrong = Some(WrongPins::with_one_more(record.wrong, now));
        let length = if record.failures < self.limit_of(&record) {
            0
        } else {
            self.start_lockout(&mut record, now)
        };
        self.records.insert(uid, record);
        length
    }

    /// Whether the lockout of `uid` can be ended at time `now` before its time. With `limited` once until the next
    /// correct PIN, because the account password does not open the keys: without the limit, whoever knows it could try
    /// PINs without end. Root is not limited: it can change the file anyway.
    pub fn early_end(&self, uid: u32, now: u64, limited: bool) -> EarlyEnd {
        match self.records.get(&uid) {
            Some(record) if now < record.locked_until => {
                if limited && record.ended_early {
                    EarlyEnd::UsedUp
                } else {
                    EarlyEnd::Possible
                }
            }
            _ => EarlyEnd::NotLocked,
        }
    }

    /// Ends the lockout of `uid` at `now` when [`Self::early_end`] says that it can be, as if its time had run out:
    /// the count of lockouts stays, so the next one is as long as it would have been
    /// (`ending_a_lock_keeps_the_length_of_the_next_one`). Returns what it found; only a `limited` end is used up.
    pub fn end_early(&mut self, uid: u32, now: u64, limited: bool) -> EarlyEnd {
        let found = self.early_end(uid, now, limited);
        if let (EarlyEnd::Possible, Some(record)) = (found, self.records.get_mut(&uid)) {
            record.locked_until = now;
            record.ended_early |= limited;
        }
        found
    }

    /// Whether the pause of every PIN was ended for `uid` and tries are left: only then may its PIN go to the TPM
    /// during a pause (`ending_a_pause_does_not_end_it_for_another_user`).
    pub fn pause_ended(&self, uid: u32) -> bool {
        self.records
            .get(&uid)
            .and_then(|record| record.pause_tries)
            .is_some_and(|tries| tries < TRIES_OF_A_PAUSE)
    }

    /// Whether `pause` can be ended for `uid`. With `limited` once until the TPM's count is below half again,
    /// whatever PINs were typed since: the tries behind the pause belong to everybody on the computer
    /// (`a_pause_is_ended_only_once_until_the_count_is_below_half`). Root is not limited.
    pub fn early_end_of_pause(&self, uid: u32, pause: Pause, limited: bool) -> EarlyEnd {
        let tries = self.records.get(&uid).and_then(|record| record.pause_tries);
        match (pause, tries) {
            (Pause::Off, _) => EarlyEnd::NotLocked,
            (Pause::Final, _) => EarlyEnd::UsedUp,
            (Pause::On, None) => EarlyEnd::Possible,
            (Pause::On, Some(tries)) if tries < TRIES_OF_A_PAUSE => EarlyEnd::NotLocked,
            (Pause::On, Some(_)) if limited => EarlyEnd::UsedUp,
            (Pause::On, Some(_)) => EarlyEnd::Possible,
        }
    }

    /// Ends `pause` for `uid` and nobody else when [`Self::early_end_of_pause`] says that it can be: three wrong
    /// PINs may follow. Returns what it found.
    pub fn end_pause(&mut self, uid: u32, pause: Pause, limited: bool) -> EarlyEnd {
        let found = self.early_end_of_pause(uid, pause, limited);
        if found == EarlyEnd::Possible {
            self.records
                .entry(uid)
                .or_insert(Record::fresh(uid))
                .pause_tries = Some(0);
        }
        found
    }

    /// Reserves one of the tries that `uid` has during a pause, before the TPM is asked, like [`Self::reserve`]:
    /// checks that run at the same time cannot spend more than there are (`one_user_cannot_use_up_the_reserve`).
    /// Returns whether there was one. [`Self::give_back_pause_try`] takes it back.
    pub fn reserve_pause_try(&mut self, uid: u32) -> bool {
        match self.records.get_mut(&uid).map(|r| &mut r.pause_tries) {
            Some(Some(tries)) if *tries < TRIES_OF_A_PAUSE => {
                *tries += 1;
                true
            }
            _ => false,
        }
    }

    /// Takes back a reserved try of a pause: the PIN was right, or the TPM did not answer.
    pub fn give_back_pause_try(&mut self, uid: u32) {
        if let Some(Some(tries)) = self.records.get_mut(&uid).map(|r| &mut r.pause_tries) {
            *tries = tries.saturating_sub(1);
        }
    }

    /// The TPM's count is below half again: everybody may end the next pause. Returns whether that changed anything.
    pub fn pause_over(&mut self) -> bool {
        let ended: Vec<u32> = self
            .records
            .values()
            .filter(|record| record.pause_tries.is_some())
            .map(|record| record.uid)
            .collect();
        for uid in &ended {
            if let Some(record) = self.records.get_mut(uid) {
                record.pause_tries = None;
            }
            self.forget_if_empty(*uid);
        }
        !ended.is_empty()
    }

    /// A correct PIN: forgets this uid's count and lockouts. That it ended a pause stays: otherwise a person who
    /// types the right PIN in between could spend the tries of everybody. So do wrong PINs that are worth telling; one
    /// or two before the right one were the person's own slip and do not add up over the weeks
    /// (`slips_of_ones_own_do_not_add_up`).
    pub fn record_pin_success(&mut self, uid: u32) {
        if let Some(record) = self.records.get_mut(&uid) {
            *record = Record {
                pause_tries: record.pause_tries,
                wrong: record
                    .wrong
                    .filter(|wrong| wrong.number >= WRONG_PINS_WORTH_TELLING),
                ..Record::fresh(uid)
            };
        }
        self.forget_if_empty(uid);
    }

    /// The wrong PINs that `uid` should hear of at time `now`: from [`WRONG_PINS_WORTH_TELLING`] on, and not older
    /// than 30 days.
    pub fn wrong_pins(&self, uid: u32, now: u64) -> Option<WrongPins> {
        let wrong = self.records.get(&uid)?.wrong?;
        (wrong.number >= WRONG_PINS_WORTH_TELLING && !wrong.too_old(now)).then_some(wrong)
    }

    /// A notification told `uid` about its wrong PINs. They stay until [`PinLock::wrong_pins_seen`].
    pub fn wrong_pins_told(&mut self, uid: u32) {
        if let Some(wrong) = self
            .records
            .get_mut(&uid)
            .and_then(|record| record.wrong.as_mut())
        {
            wrong.told = wrong.number;
        }
    }

    /// `uid` has seen its wrong PINs on the settings page: they are forgotten. The lock keeps its count.
    pub fn wrong_pins_seen(&mut self, uid: u32) {
        if let Some(record) = self.records.get_mut(&uid) {
            record.wrong = None;
        }
        self.forget_if_empty(uid);
    }

    /// The state to save: one record per uid that has one, sorted by uid.
    pub fn records(&self) -> Vec<Record> {
        self.records.values().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_pins_are_told_after_a_right_one() {
        let mut lock = PinLock::new(5, 60, 3600);
        for now in [100, 160, 220, 280] {
            lock.reserve(1000, now).unwrap();
            lock.settle_failed(1000, now);
        }
        lock.record_pin_success(1000);
        let wrong = lock.wrong_pins(1000, 300).unwrap();
        assert_eq!((wrong.number, wrong.first, wrong.last), (4, 100, 280));
        assert!(wrong.untold());
        assert_eq!(lock.check(1000, 300), Ok(()), "they lock nobody");
        assert_eq!(lock.wrong_pins(1001, 300), None);
        // Told, and three more: that is news again, about all of them.
        lock.wrong_pins_told(1000);
        assert!(!lock.wrong_pins(1000, 300).unwrap().untold());
        for now in [400, 410, 420] {
            assert!(!lock.wrong_pins(1000, now).unwrap().untold());
            lock.record_failure(1000, now);
        }
        assert!(lock.wrong_pins(1000, 430).unwrap().untold());
        assert_eq!(lock.wrong_pins(1000, 430).unwrap().number, 7);
    }

    #[test]
    fn two_wrong_pins_are_not_reported() {
        let mut lock = PinLock::new(5, 60, 3600);
        lock.record_failure(1000, 1);
        lock.record_failure(1000, 2);
        assert_eq!(lock.wrong_pins(1000, 3), None);
    }

    #[test]
    fn slips_of_ones_own_do_not_add_up() {
        let mut lock = PinLock::new(5, 60, 3600);
        for day in 0..10 {
            lock.record_failure(1000, day * 86_400);
            lock.record_failure(1000, day * 86_400 + 5);
            lock.record_pin_success(1000);
            assert_eq!(lock.wrong_pins(1000, day * 86_400 + 10), None);
        }
        assert!(lock.records().is_empty());
    }

    #[test]
    fn a_pin_that_was_refused_unread_is_not_counted_as_wrong() {
        let mut lock = PinLock::new(3, 60, 3600);
        for _ in 0..3 {
            lock.record_failure(1000, 10);
        }
        // Locked: neither of these is looked at.
        lock.record_failure(1000, 20);
        assert!(lock.reserve(1000, 20).is_err());
        assert_eq!(lock.wrong_pins(1000, 20).unwrap().number, 3);
        // One that the TPM could not check is given back.
        lock.reserve(1000, 100).unwrap();
        lock.give_back(1000);
        assert_eq!(lock.wrong_pins(1000, 100).unwrap().number, 3);
    }

    #[test]
    fn seen_wrong_pins_are_forgotten() {
        let mut lock = PinLock::new(5, 60, 3600);
        for _ in 0..4 {
            lock.record_failure(1000, 10);
        }
        lock.wrong_pins_seen(1000);
        assert_eq!(lock.wrong_pins(1000, 10), None);
        assert_eq!(lock.records()[0].failures, 4, "the lock counts on");
        lock.record_pin_success(1000);
        assert!(lock.records().is_empty());
        // So are those that nobody looked at for 30 days, and the next one starts anew.
        for _ in 0..4 {
            lock.record_failure(1000, 10);
        }
        assert!(lock.wrong_pins(1000, 10 + WRONG_PINS_KEPT - 1).is_some());
        assert_eq!(lock.wrong_pins(1000, 10 + WRONG_PINS_KEPT), None);
        lock.record_pin_success(1000);
        lock.record_failure(1000, 10 + WRONG_PINS_KEPT);
        assert_eq!(lock.records()[0].wrong.unwrap().number, 1);
    }

    #[test]
    fn a_pause_is_ended_only_once_until_the_count_is_below_half() {
        let mut lock = PinLock::new(5, 60, 3600);
        assert_eq!(lock.end_pause(1000, Pause::Off, true), EarlyEnd::NotLocked);
        assert!(!lock.reserve_pause_try(1000), "nobody ended a pause");
        assert_eq!(lock.end_pause(1000, Pause::On, true), EarlyEnd::Possible);
        // Nothing holds this person back while tries are left.
        assert_eq!(lock.end_pause(1000, Pause::On, true), EarlyEnd::NotLocked);
        for _ in 0..3 {
            assert!(lock.reserve_pause_try(1000));
        }
        assert!(!lock.reserve_pause_try(1000));
        assert_eq!(lock.end_pause(1000, Pause::On, true), EarlyEnd::UsedUp);
        assert!(lock.pause_over());
        assert!(!lock.pause_over(), "nothing is left to forget");
        assert_eq!(lock.records(), vec![]);
        assert_eq!(lock.end_pause(1000, Pause::On, true), EarlyEnd::Possible);
    }

    #[test]
    fn a_right_pin_does_not_give_the_early_end_of_a_pause_back() {
        let mut lock = PinLock::new(5, 60, 3600);
        lock.end_pause(1000, Pause::On, true);
        for _ in 0..3 {
            // A wrong PIN, and a right one after it, as long as there are tries.
            lock.reserve(1000, 0).unwrap();
            assert!(lock.reserve_pause_try(1000));
            lock.settle_failed(1000, 0);
            lock.reserve(1000, 0).unwrap();
            if lock.reserve_pause_try(1000) {
                lock.give_back_pause_try(1000);
                lock.record_pin_success(1000);
            } else {
                lock.give_back(1000);
            }
        }
        assert!(!lock.reserve_pause_try(1000));
        assert_eq!(lock.end_pause(1000, Pause::On, true), EarlyEnd::UsedUp);
    }

    #[test]
    fn root_ends_a_pause_again_and_nobody_ends_the_last_try() {
        let mut lock = PinLock::new(5, 60, 3600);
        for _ in 0..2 {
            assert_eq!(lock.end_pause(1000, Pause::On, false), EarlyEnd::Possible);
            for _ in 0..3 {
                assert!(lock.reserve_pause_try(1000));
            }
        }
        for limited in [true, false] {
            let found = lock.end_pause(1001, Pause::Final, limited);
            assert_eq!(found, EarlyEnd::UsedUp);
        }
        assert!(!lock.pause_ended(1001));
    }

    #[test]
    fn one_password_ends_a_lock_and_a_pause() {
        use EarlyEnd::{NotLocked, Possible, UsedUp};
        for (one, other, both) in [
            (Possible, UsedUp, Possible),
            (Possible, NotLocked, Possible),
            (UsedUp, NotLocked, UsedUp),
            (NotLocked, NotLocked, NotLocked),
        ] {
            assert_eq!(one.or(other), both);
            assert_eq!(other.or(one), both);
        }
    }

    /// Counts wrong PINs of uid 1000 at `now` until a lockout starts; returns its length.
    fn until_locked(lock: &mut PinLock, now: u64) -> u64 {
        loop {
            let length = lock.record_failure(1000, now);
            if length > 0 {
                return length;
            }
        }
    }

    #[test]
    fn a_pin_lock_is_ended_early_only_once_until_the_right_pin() {
        let mut lock = PinLock::new(5, 180, 24 * 3600);
        assert_eq!(lock.end_early(1000, 0, true), EarlyEnd::NotLocked);
        until_locked(&mut lock, 0);
        assert_eq!(lock.end_early(1000, 10, true), EarlyEnd::Possible);
        assert_eq!(lock.check(1000, 10), Ok(()));
        until_locked(&mut lock, 20);
        assert_eq!(lock.end_early(1000, 30, true), EarlyEnd::UsedUp);
        assert!(lock.check(1000, 30).is_err());
        // Root is not limited, and does not use up the person's one time.
        assert_eq!(lock.end_early(1000, 30, false), EarlyEnd::Possible);
        lock.record_pin_success(1000);
        until_locked(&mut lock, 40);
        assert_eq!(lock.end_early(1000, 50, false), EarlyEnd::Possible);
        until_locked(&mut lock, 60);
        assert_eq!(lock.end_early(1000, 70, true), EarlyEnd::Possible);
    }

    #[test]
    fn ending_a_lock_keeps_the_length_of_the_next_one() {
        let mut lock = PinLock::new(5, 180, 24 * 3600);
        assert_eq!(until_locked(&mut lock, 0), 180);
        lock.end_early(1000, 10, true);
        // The tries that follow a lock, not the five of a start.
        assert_eq!(lock.record_failure(1000, 11), 0);
        assert_eq!(lock.record_failure(1000, 12), 0);
        assert_eq!(lock.record_failure(1000, 13), 300);
    }

    #[test]
    fn a_lock_that_ran_out_meanwhile_does_not_use_up_the_early_end() {
        let mut lock = PinLock::new(5, 180, 24 * 3600);
        until_locked(&mut lock, 0);
        assert_eq!(lock.end_early(1000, 180, true), EarlyEnd::NotLocked);
        until_locked(&mut lock, 200);
        assert_eq!(lock.end_early(1000, 210, true), EarlyEnd::Possible);
    }

    #[test]
    fn the_default_lockouts_are_3_5_10_and_15_minutes_and_then_double() {
        let mut lock = PinLock::new(5, 180, 24 * 3600);
        let mut now = 0;
        let mut minutes = Vec::new();
        let mut tries = Vec::new();
        for _ in 0..12 {
            let mut wrong = 1;
            let mut length = lock.record_failure(1000, now);
            while length == 0 {
                wrong += 1;
                length = lock.record_failure(1000, now);
            }
            minutes.push(length / 60);
            tries.push(wrong);
            now += length;
        }
        assert_eq!(
            minutes,
            [3, 5, 10, 15, 30, 60, 120, 240, 480, 960, 1440, 1440]
        );
        assert_eq!(tries, [5, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3]);
        lock.record_pin_success(1000);
        assert_eq!(lock.record_failure(1000, now), 0);
        for _ in 0..3 {
            assert_eq!(lock.record_failure(1000, now), 0);
        }
        assert_eq!(
            lock.record_failure(1000, now),
            180,
            "the right PIN starts again"
        );
    }

    #[test]
    fn after_a_lockout_three_wrong_pins_start_the_next() {
        let mut lock = PinLock::new(5, 180, 3600);
        for _ in 0..5 {
            lock.reserve(1000, 0).unwrap();
        }
        assert_eq!(lock.settle_failed(1000, 0), 180);
        for _ in 0..3 {
            lock.reserve(1000, 200).unwrap();
        }
        assert_eq!(lock.reserve(1000, 200), Err(PinLockError::Busy));
        assert_eq!(lock.settle_failed(1000, 200), 300);
        let mut strict = PinLock::new(2, 180, 3600);
        for _ in 0..2 {
            strict.record_failure(1000, 0);
        }
        assert_eq!(strict.record_failure(1000, 200), 0);
        assert_eq!(
            strict.record_failure(1000, 200),
            300,
            "never more than the limit"
        );
    }

    #[test]
    fn a_length_the_administrator_chose_doubles_from_the_start() {
        let mut lock = PinLock::new(1, 15 * 60, 24 * 3600);
        assert_eq!(lock.record_failure(1000, 0), 900);
        assert_eq!(lock.record_failure(1000, 900), 1800);
        assert_eq!(lock.record_failure(1000, 2700), 3600);
    }

    #[test]
    fn failures_of_one_uid_never_touch_another() {
        let mut lock = PinLock::new(3, 60, 3600);
        for _ in 0..4096 {
            lock.record_failure(990, 0);
        }
        assert_eq!(lock.check(1000, 0), Ok(()));
        assert!(lock.records().iter().all(|record| record.uid != 1000));
    }

    #[test]
    fn lockout_starts_at_the_limit_and_ends_after_the_delay() {
        let mut lock = PinLock::new(3, 60, 3600);
        assert_eq!(lock.record_failure(1000, 0), 0);
        assert_eq!(lock.record_failure(1000, 0), 0);
        assert_eq!(lock.check(1000, 0), Ok(()));
        assert_eq!(lock.record_failure(1000, 0), 60);
        assert_eq!(
            lock.check(1000, 59),
            Err(PinLockError::Locked {
                retry_after_secs: 1
            })
        );
        assert_eq!(lock.check(1000, 60), Ok(()));
    }

    #[test]
    fn each_repeat_lockout_doubles_the_delay_up_to_the_cap() {
        let mut lock = PinLock::new(1, 60, 200);
        let lengths: Vec<u64> = [0, 100, 300, 700]
            .iter()
            .map(|now| lock.record_failure(1000, *now))
            .collect();
        assert_eq!(lengths, vec![60, 120, 200, 200]);
    }

    #[test]
    fn only_a_correct_pin_resets_only_its_own_uid() {
        let mut lock = PinLock::new(5, 60, 3600);
        lock.record_failure(1000, 0);
        lock.record_failure(1000, 0);
        lock.record_failure(2000, 0);
        lock.record_pin_success(1000);
        assert_eq!(
            lock.records(),
            vec![Record {
                uid: 2000,
                failures: 1,
                lockouts: 0,
                locked_until: 0,
                ended_early: false,
                pause_tries: None,
                wrong: Some(WrongPins {
                    number: 1,
                    first: 0,
                    last: 0,
                    told: 0,
                }),
            }]
        );
    }

    #[test]
    fn saved_records_restore_the_same_state() {
        let mut lock = PinLock::new(3, 60, 3600);
        for _ in 0..3 {
            lock.record_failure(1000, 0);
        }
        lock.record_failure(2000, 0);
        let saved = lock.records();
        let restored = PinLock::restore(3, 60, 3600, 0, saved.clone()).unwrap();
        assert_eq!(restored.records(), saved);
        assert_eq!(restored.check(1000, 30), lock.check(1000, 30));
        assert!(restored.check(1000, 30).is_err());
        assert_eq!(restored.check(1000, 60), Ok(()));
        assert_eq!(restored.check(2000, 0), Ok(()));
    }

    #[test]
    fn a_uid_that_appears_twice_is_refused() {
        let twice = Record {
            uid: 1000,
            failures: 1,
            lockouts: 0,
            locked_until: 0,
            ended_early: false,
            pause_tries: None,
            wrong: None,
        };
        assert_eq!(
            PinLock::restore(3, 60, 3600, 0, vec![twice.clone(), twice]).unwrap_err(),
            PinLockError::BadRecords
        );
    }

    #[test]
    fn a_lowered_limit_locks_only_the_users_who_passed_it() {
        // Saved when the limit was five; the limit is three now (R-13, #355).
        let records = vec![
            Record {
                uid: 1000,
                failures: 4,
                lockouts: 0,
                locked_until: 0,
                ended_early: false,
                pause_tries: None,
                wrong: None,
            },
            Record {
                uid: 1001,
                failures: 2,
                lockouts: 0,
                locked_until: 0,
                ended_early: false,
                pause_tries: None,
                wrong: None,
            },
        ];
        let lock = PinLock::restore(3, 60, 3600, 500, records).unwrap();
        assert_eq!(
            lock.check(1000, 510),
            Err(PinLockError::Locked {
                retry_after_secs: 50
            })
        );
        assert_eq!(lock.check(1000, 560), Ok(()));
        // The user who is under the new limit keeps their count and is not locked.
        assert_eq!(lock.check(1001, 510), Ok(()));
        assert_eq!(
            lock.records()
                .iter()
                .find(|r| r.uid == 1001)
                .map(|r| r.failures),
            Some(2)
        );
    }

    #[test]
    fn at_most_the_limit_of_attempts_are_in_flight() {
        let mut lock = PinLock::new(3, 60, 3600);
        for _ in 0..3 {
            assert_eq!(lock.reserve(1000, 0), Ok(()));
        }
        // Three tries are running: a fourth would be one too many for the TPM, wrong or not.
        assert_eq!(lock.reserve(1000, 0), Err(PinLockError::Busy));
        // Another user is not affected.
        assert_eq!(lock.reserve(2000, 0), Ok(()));
        // One comes back without an answer from the TPM: there is room again.
        lock.give_back(1000);
        assert_eq!(lock.reserve(1000, 0), Ok(()));
    }

    #[test]
    fn a_reserved_try_that_fails_starts_the_lockout_at_the_limit() {
        let mut lock = PinLock::new(2, 60, 3600);
        lock.reserve(1000, 0).unwrap();
        lock.reserve(1000, 0).unwrap();
        assert_eq!(lock.settle_failed(1000, 0), 60);
        assert_eq!(
            lock.reserve(1000, 10),
            Err(PinLockError::Locked {
                retry_after_secs: 50
            })
        );
        // The second failure arrives while the user is locked: not counted again.
        assert_eq!(lock.settle_failed(1000, 10), 0);
        // After the lockout the count starts again.
        assert_eq!(lock.reserve(1000, 61), Ok(()));
    }

    #[test]
    fn a_correct_pin_in_between_forgets_the_tries_that_were_running() {
        let mut lock = PinLock::new(3, 60, 3600);
        lock.reserve(1000, 0).unwrap();
        lock.reserve(1000, 0).unwrap();
        lock.record_pin_success(1000);
        // The second try ends wrong after the right one: nothing is counted for it.
        assert_eq!(lock.settle_failed(1000, 0), 0);
        assert_eq!(lock.reserve(1000, 0), Ok(()));
    }

    #[test]
    fn giving_back_the_last_try_leaves_no_record() {
        let mut lock = PinLock::new(3, 60, 3600);
        lock.reserve(1000, 0).unwrap();
        lock.give_back(1000);
        assert!(lock.records().is_empty());
        lock.give_back(1000);
    }
}
