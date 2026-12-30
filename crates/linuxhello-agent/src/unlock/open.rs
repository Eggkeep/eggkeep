//! Opens a user's unlock window after a finger or the face opened the screen, or after the PIN in the
//! passkey window (ADR-0029, amendment of 2026-12-28; #829).
//!
//! Writing the unlock index takes a hardware TPM seconds, so it happens after the person was let in, on a
//! thread of its own. A lock in the meantime wins: the window is not opened, or closed again
//! (`an_open_that_ends_late_does_not_undo_a_later_lock`).

use std::sync::Arc;

use linuxhello_tpm_provider::wire::Auth;

use crate::passkeylist::Locks;
use crate::unlock::loginline::LoginLine;
use crate::unlock::Closer;

/// What opens the windows and knows whether the PIN was typed: the TPM provider, through the users' PIN
/// records.
pub trait Opener: Closer {
    /// Whether the PIN of `uid` was typed since the machine started; `false` whenever the TPM does not say so.
    fn pin_typed_since_start(&self, uid: u32) -> bool;

    /// Opens the window of `uid` after a match. Whether it is open now.
    fn open_after_match(&self, uid: u32) -> bool;

    /// Opens the window of `uid` with the stretched right PIN `pin`. Whether it is open now.
    fn open_with_pin(&self, uid: u32, pin: Auth) -> bool;
}

/// Opens windows, and lets a later lock win.
#[derive(Clone)]
pub struct Openings {
    /// What opens and closes.
    opener: Arc<dyn Opener>,
    /// Counts the locks that the Agent heard of.
    locks: Arc<Locks>,
    /// The login screen's line, which the first right PIN removes; `None` when there is none.
    line: Option<Arc<LoginLine>>,
}

impl Openings {
    /// Opens through `opener`; `locks` counts the locks.
    pub fn new(opener: Arc<dyn Opener>, locks: Arc<Locks>) -> Self {
        Self {
            opener,
            locks,
            line: None,
        }
    }

    /// The same, taking the login screen's `line` away at the first right PIN.
    #[must_use]
    pub fn with_login_line(self, line: Arc<LoginLine>) -> Self {
        Self {
            line: Some(line),
            ..self
        }
    }

    /// The PIN was right at the login or the lock screen, which opens the window by itself.
    pub fn pin_typed(&self) {
        if let Some(line) = &self.line {
            line.pin_typed();
        }
    }

    /// Whether the PIN of `uid` was typed since the machine started.
    pub fn pin_typed_since_start(&self, uid: u32) -> bool {
        self.opener.pin_typed_since_start(uid)
    }

    /// Opens the window of `uid` on a thread of its own, after a finger or the face opened the screen.
    pub fn after_match(&self, uid: u32) {
        self.start(uid, move |opener| opener.open_after_match(uid));
    }

    /// Opens the window of `uid` on a thread of its own, after the right PIN `pin` in the passkey window.
    pub fn after_passkey_pin(&self, uid: u32, pin: Auth) {
        self.pin_typed();
        self.start(uid, move |opener| opener.open_with_pin(uid, pin));
    }

    /// Runs `open` on a thread of its own. The locks are counted now, before the thread starts.
    fn start(&self, uid: u32, open: impl FnOnce(&dyn Opener) -> bool + Send + 'static) {
        let (this, before) = (self.clone(), self.locks.count());
        std::thread::spawn(move || this.open(uid, before, open));
    }

    /// Runs `open` unless the screen was locked since `before` locks, and closes the window again when it
    /// was locked meanwhile.
    fn open(&self, uid: u32, before: u64, open: impl FnOnce(&dyn Opener) -> bool) {
        if self.locks.count() != before {
            return;
        }
        let opened = open(&*self.opener);
        eprintln!(
            "linuxhello-agent: opening an unlock window {}",
            if opened { "succeeded" } else { "failed" }
        );
        if self.locks.count() != before && self.opener.close(uid).is_err() {
            eprintln!("linuxhello-agent: closing an unlock window after a late opening failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unlock::loginline::Says;
    use crate::unlock::CloseFault;
    use linuxhello_tpm_provider::wire::AUTH_BYTES;
    use std::sync::Mutex;

    /// Records what is asked of the TPM, and locks the screen while it opens when told to.
    #[derive(Default)]
    struct Tpm {
        did: Mutex<Vec<&'static str>>,
        locked_while_opening: Option<Arc<Locks>>,
    }

    impl Closer for Tpm {
        fn holders(&self) -> Vec<u32> {
            vec![1000]
        }
        fn close(&self, _: u32) -> Result<(), CloseFault> {
            self.did.lock().unwrap().push("close");
            Ok(())
        }
    }

    impl Opener for Tpm {
        fn pin_typed_since_start(&self, _: u32) -> bool {
            true
        }
        fn open_after_match(&self, _: u32) -> bool {
            self.did.lock().unwrap().push("open");
            if let Some(locks) = &self.locked_while_opening {
                locks.note();
            }
            true
        }
        fn open_with_pin(&self, uid: u32, _: Auth) -> bool {
            self.open_after_match(uid)
        }
    }

    #[test]
    fn an_open_that_ends_late_does_not_undo_a_later_lock() {
        let locks = Arc::new(Locks::default());
        let tpm = Arc::new(Tpm {
            locked_while_opening: Some(Arc::clone(&locks)),
            ..Tpm::default()
        });
        let openings = Openings::new(tpm.clone(), Arc::clone(&locks));
        openings.open(1000, locks.count(), |tpm| tpm.open_after_match(1000));
        assert_eq!(*tpm.did.lock().unwrap(), ["open", "close"]);
    }

    #[test]
    fn a_right_pin_takes_the_login_line_away() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("login.conf");
        for passkey in [false, true] {
            let line = Arc::new(LoginLine::new(&path));
            line.settle(Some(Says::PinFirst));
            assert!(path.exists());
            let openings = Openings::new(Arc::new(Tpm::default()), Arc::new(Locks::default()))
                .with_login_line(line);
            if passkey {
                openings.after_passkey_pin(1000, Auth::new([0; AUTH_BYTES]));
            } else {
                openings.pin_typed();
            }
            assert!(!path.exists(), "passkey {passkey}");
        }
    }

    #[test]
    fn a_lock_before_the_opening_starts_leaves_the_window_closed() {
        let locks = Arc::new(Locks::default());
        let tpm = Arc::new(Tpm::default());
        let openings = Openings::new(tpm.clone(), Arc::clone(&locks));
        let before = locks.count();
        locks.note();
        openings.open(1000, before, |tpm| tpm.open_after_match(1000));
        assert!(tpm.did.lock().unwrap().is_empty());
    }

    #[test]
    fn without_a_lock_the_window_stays_open() {
        let locks = Arc::new(Locks::default());
        let tpm = Arc::new(Tpm::default());
        let openings = Openings::new(tpm.clone(), Arc::clone(&locks));
        openings.open(1000, locks.count(), |tpm| tpm.open_after_match(1000));
        assert_eq!(*tpm.did.lock().unwrap(), ["open"]);
    }
}
