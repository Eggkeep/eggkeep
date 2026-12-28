//! One PIN for a round of changes to a person's fingers and face, and for how long (ADR-0027, amendment of
//! 2026-12-28; #827).
//!
//! In plain words: adding or deleting a finger or a face asks for the PIN, because any program of the
//! person can call the Agent. Somebody who adds three fingers would type it three times. With
//! `OpenEnrolment` they type it once, and from then on the one connection that asked may add and delete:
//! until it closes its prompt or leaves the bus, until a screen locks, for [`QUIET`] after the last change,
//! and for [`LONGEST`] after the PIN at most.
//!
//! C4 component: `dbusApi` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

use std::time::Duration;

use crate::audit::Action;

/// How long a round stays open after its last change ended, or after the PIN when there was none.
pub const QUIET: Duration = Duration::from_secs(60);

/// How long after the PIN a round allows a new change, whatever its caller does meanwhile.
pub const LONGEST: Duration = Duration::from_secs(300);

/// Whether a round lets `action` happen without the PIN: only the four changes to fingers and the face
/// (`a_round_allows_nothing_but_fingers_and_the_face`).
pub fn covers(action: Action) -> bool {
    matches!(
        action,
        Action::Enrolment | Action::FingerDeletion | Action::FaceEnrolment | Action::FaceDeletion
    )
}

/// A round that a PIN opened.
#[derive(Debug)]
pub(crate) struct Round {
    /// The time of the request layer at which the PIN opened it.
    opened: Duration,
    /// When the last change ended; [`Self::opened`] before the first.
    quiet_since: Duration,
    /// Whether a change runs now.
    changing: bool,
    /// How many locks the Agent had heard of when it was opened.
    locks: u64,
}

impl Round {
    /// A round opened at `now` after `locks` locks.
    pub(crate) fn new(now: Duration, locks: u64) -> Self {
        Self {
            opened: now,
            quiet_since: now,
            changing: false,
            locks,
        }
    }

    /// Whether a new change may start at `now`, after `locks` locks.
    pub(crate) fn allows(&self, now: Duration, locks: u64) -> bool {
        locks == self.locks
            && now < self.opened + LONGEST
            && (self.changing || now < self.quiet_since + QUIET)
    }

    /// Whether the round is worth keeping at `now`: it allows a change, or one still runs, which is not cut
    /// off (`a_round_closes_after_a_minute_without_a_change_and_after_five_in_any_case`).
    pub(crate) fn lives(&self, now: Duration, locks: u64) -> bool {
        self.allows(now, locks) || (locks == self.locks && self.changing)
    }

    /// Notes that a change starts.
    pub(crate) fn change_starts(&mut self) {
        self.changing = true;
    }

    /// Notes that a change ended at `now`, however it ended. The minute starts again.
    pub(crate) fn change_ended(&mut self, now: Duration) {
        self.changing = false;
        self.quiet_since = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn a_round_closes_after_a_minute_without_a_change_and_after_five_in_any_case() {
        let mut round = Round::new(at(100), 0);
        assert!(round.allows(at(159), 0));
        assert!(!round.allows(at(160), 0) && !round.lives(at(160), 0));
        // A change that runs for two minutes is not cut off, and the minute starts when it ended.
        round.change_starts();
        assert!(round.allows(at(220), 0));
        round.change_ended(at(220));
        assert!(round.allows(at(279), 0));
        assert!(!round.allows(at(280), 0));
        // Five minutes after the PIN no new change starts; the one that runs goes on.
        round.change_ended(at(390));
        assert!(round.allows(at(399), 0));
        round.change_starts();
        assert!(!round.allows(at(400), 0));
        assert!(round.lives(at(430), 0));
        round.change_ended(at(430));
        assert!(!round.lives(at(430), 0));
    }

    #[test]
    fn a_lock_closes_a_round_also_while_a_change_runs() {
        let mut round = Round::new(at(0), 3);
        assert!(round.allows(at(1), 3));
        round.change_starts();
        assert!(!round.allows(at(1), 4) && !round.lives(at(1), 4));
    }

    #[test]
    fn a_round_allows_nothing_but_fingers_and_the_face() {
        for action in [
            Action::Enrolment,
            Action::FingerDeletion,
            Action::FaceEnrolment,
            Action::FaceDeletion,
        ] {
            assert!(covers(action), "{action:?}");
        }
        for action in [
            Action::SignIn,
            Action::PinSet,
            Action::PinChange,
            Action::Reset,
            Action::PinLockEnd,
            Action::PasskeyFile,
            Action::PolicyChange,
            Action::PasskeyList,
            Action::EnrolmentRound,
        ] {
            assert!(!covers(action), "{action:?}");
        }
    }
}
