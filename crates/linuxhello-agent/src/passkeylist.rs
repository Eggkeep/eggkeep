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

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::orchestrator::Cancel;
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
///
/// It also ends what waits for somebody at the unlocked screen ([`Locks::watch`]), of that person alone.
#[derive(Debug, Default)]
pub struct Locks {
    /// How many such moments there were.
    count: AtomicU64,
    /// What ends at the next one, by a number of its own.
    waiting: Mutex<HashMap<u64, Waiting>>,
    /// The next such number.
    next: AtomicU64,
}

/// An attempt that ends when its person's screen locks.
#[derive(Debug)]
struct Waiting {
    /// The person.
    uid: u32,
    /// Ends the attempt.
    stop: Cancel,
    /// Set first, so that nothing it still says counts.
    locked: Arc<AtomicBool>,
}

/// The watch over one attempt; it ends when this is dropped.
#[derive(Debug)]
pub struct LockWatch {
    /// Where it is kept.
    locks: Arc<Locks>,
    /// Its number there.
    number: u64,
    /// Whether the screen was locked since.
    locked: Arc<AtomicBool>,
}

impl LockWatch {
    /// Whether the person's screen was locked since the watch began, if only for a moment.
    pub fn was_locked(&self) -> bool {
        self.locked.load(Ordering::SeqCst)
    }
}

impl Drop for LockWatch {
    fn drop(&mut self) {
        self.locks.waiting().remove(&self.number);
    }
}

impl Locks {
    /// Notes `event` when it is such a moment. The end of a session is none: sessions end all the time, a
    /// cron job's and a remote one's too, and when a person's own ends, the connection that asked for the
    /// list ends with it (`the_end_of_some_session_closes_no_passkey_list`).
    pub fn hear(&self, event: UnlockEvent) {
        match event {
            UnlockEvent::Locked { uid: Some(uid) } => {
                self.count.fetch_add(1, Ordering::SeqCst);
                self.end_what_waits(Some(uid));
            }
            // Whose screen is not known: everybody's, the safe direction.
            UnlockEvent::Locked { uid: None } | UnlockEvent::PrepareForSleep => self.note(),
            UnlockEvent::Started | UnlockEvent::SessionRemoved => {}
        }
    }

    /// Notes one such moment, for everybody.
    pub fn note(&self) {
        self.count.fetch_add(1, Ordering::SeqCst);
        self.end_what_waits(None);
    }

    /// Ends the attempt behind `stop` when the screen of `uid` locks, until what this returns is dropped
    /// (`a_lock_ends_what_waits_for_that_person`).
    #[must_use]
    pub fn watch(self: &Arc<Self>, uid: u32, stop: Cancel) -> LockWatch {
        let number = self.next.fetch_add(1, Ordering::SeqCst);
        let locked = Arc::new(AtomicBool::new(false));
        let waiting = Waiting {
            uid,
            stop,
            locked: Arc::clone(&locked),
        };
        self.waiting().insert(number, waiting);
        LockWatch {
            locks: Arc::clone(self),
            number,
            locked,
        }
    }

    /// Ends every attempt that waits for `uid`, or for anybody.
    fn end_what_waits(&self, uid: Option<u32>) {
        for waiting in self.waiting().values() {
            if uid.is_none_or(|uid| uid == waiting.uid) {
                waiting.locked.store(true, Ordering::SeqCst);
                waiting.stop.cancel();
            }
        }
    }

    /// What waits. A thread that panicked while it held this left it whole: each change is one step.
    fn waiting(&self) -> MutexGuard<'_, HashMap<u64, Waiting>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many there were.
    pub fn count(&self) -> u64 {
        self.count.load(Ordering::SeqCst)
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

    /// R-35: a finger that opens the screen must not answer a `sudo` that waits behind it.
    #[test]
    fn a_lock_ends_what_waits_for_that_person() {
        let locks = Arc::new(Locks::default());
        let (mine, theirs, over) = (Cancel::default(), Cancel::default(), Cancel::default());
        let my_watch = locks.watch(1000, mine.clone());
        let their_watch = locks.watch(1001, theirs.clone());
        drop(locks.watch(1000, over.clone()));
        locks.hear(UnlockEvent::SessionRemoved);
        assert!(!my_watch.was_locked() && !mine.is_cancelled());
        locks.hear(UnlockEvent::Locked { uid: Some(1000) });
        assert!(my_watch.was_locked() && mine.is_cancelled());
        assert!(!their_watch.was_locked() && !theirs.is_cancelled());
        assert!(!over.is_cancelled(), "that attempt had ended");
        for everybody in [
            UnlockEvent::Locked { uid: None },
            UnlockEvent::PrepareForSleep,
        ] {
            let stop = Cancel::default();
            let watch = locks.watch(1001, stop.clone());
            locks.hear(everybody);
            assert!(watch.was_locked() && stop.is_cancelled());
        }
    }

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
