//! Who may see a person's list of passkeys and delete from it, and for how long (ADR-0027, amendment of
//! 2026-12-26; #762).
//!
//! In plain words: the settings page shows which passkeys this computer has. The names of the accounts
//! are for the person alone, and any program of theirs can call the Agent, so the person types their PIN
//! first. From then on the one connection that asked may read the list and delete a passkey: until it
//! closes its prompt or leaves the bus, until a screen locks, and for [`OPEN_FOR`] at most.
//!
//! The Agent keeps no name for an open list, only which number stands for which passkey. The names come
//! from the Credential Index each time.
//!
//! C4 component: `dbusApi` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::unlock::UnlockEvent;

/// How long a list stays open after the PIN, whatever its caller does meanwhile.
pub const OPEN_FOR: Duration = Duration::from_secs(300);

/// One passkey of `GetPasskeys`: its number in the list, the website, the account name, the display name,
/// and when it was made, in seconds since the Unix epoch.
pub type Listed = (u32, String, String, String, u64);

/// A user, and the number and handle of each passkey in the list that is open for them.
pub type Numbered = (u32, Vec<(u32, [u8; 16])>);

/// Counts the moments at which every open list ends: a screen locked or the machine goes to sleep. It does
/// not say whose screen, so a lock of one person closes the lists of all, the safe direction.
#[derive(Debug, Default)]
pub struct Locks(AtomicU64);

impl Locks {
    /// Notes `event` when it is such a moment. The end of a session is none: sessions end all the time, a
    /// cron job's and a remote one's too, and when a person's own ends, the connection that asked for the
    /// list ends with it (`the_end_of_some_session_closes_no_passkey_list`).
    pub fn hear(&self, event: UnlockEvent) {
        match event {
            UnlockEvent::Locked { .. } | UnlockEvent::PrepareForSleep => self.note(),
            UnlockEvent::Started | UnlockEvent::SessionRemoved => {}
        }
    }

    /// Notes one such moment.
    pub fn note(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }

    /// How many there were.
    pub fn count(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// A list that a PIN opened.
#[derive(Debug)]
pub(crate) struct OpenList {
    /// The time of the request layer at which it closes.
    until: Duration,
    /// [`Locks::count`] when it was opened.
    locks: u64,
    /// The handles of its passkeys in the Credential Index; the number of one is its place, from 1.
    handles: Vec<[u8; 16]>,
}

impl OpenList {
    /// The list of `handles`, opened at `now` after `locks` locks.
    pub(crate) fn new(now: Duration, locks: u64, handles: Vec<[u8; 16]>) -> Self {
        Self {
            until: now + OPEN_FOR,
            locks,
            handles,
        }
    }

    /// Whether it is still open at `now`, after `locks` locks.
    pub(crate) fn is_open(&self, now: Duration, locks: u64) -> bool {
        now < self.until && locks == self.locks
    }

    /// Its passkeys with their numbers.
    pub(crate) fn numbered(&self) -> Vec<(u32, [u8; 16])> {
        (1..).zip(self.handles.iter().copied()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_some_session_closes_no_passkey_list() {
        let locks = Locks::default();
        let list = OpenList::new(Duration::ZERO, locks.count(), vec![[1; 16]]);
        locks.hear(UnlockEvent::SessionRemoved);
        locks.hear(UnlockEvent::Started);
        assert!(list.is_open(Duration::ZERO, locks.count()));
        for event in [
            UnlockEvent::Locked { uid: Some(1001) },
            UnlockEvent::Locked { uid: None },
            UnlockEvent::PrepareForSleep,
        ] {
            let list = OpenList::new(Duration::ZERO, locks.count(), vec![[1; 16]]);
            locks.hear(event);
            assert!(!list.is_open(Duration::ZERO, locks.count()), "{event:?}");
        }
    }
}
