//! The file that tells SDDM's login screen that the PIN is needed first (ADR-0016, amendment of
//! 2026-12-28; #859).
//!
//! In plain words: after a start of the computer a finger and the face count only once the PIN was typed.
//! The login screen cannot ask the Agent about it, because it opens a sign-in only after Enter. So the
//! Agent keeps a small file while that is so, and the layer over the login screen's theme reads it when
//! the screen opens and again while it is open. The file holds one of two fixed settings and names nobody
//! (`the_file_names_nobody`); the words that people read are in the theme, so nothing that writes the file
//! chooses them.
//!
//! While too many wrong PINs keep the PIN paused, "use your PIN" would send people to a PIN that is refused.
//! The file then says that instead, and the theme names the account password
//! (`a_paused_pin_is_not_asked_for`). A pause begins and ends by itself, so the Agent looks again until the
//! line goes (`the_line_follows_the_pause`). A person's own lock after too many wrong PINs counts like the
//! pause (`a_locked_pin_is_not_asked_for`, #883), and the words are the same: a sentence of its own would tell
//! everybody in front of the screen that somebody typed wrong PINs for an account.
//!
//! A security chip can take many seconds after a start until it answers, and people sign in before that. So the
//! line does not wait for it: right after the start of the computer nobody can have typed a PIN yet. What the
//! chip knows, that a PIN was typed or is paused, corrects the line once it answers
//! (`the_line_does_not_wait_for_a_slow_chip`).
//!
//! The line goes with the first right PIN of anyone (`the_line_is_there_until_the_first_right_pin`):
//! an account that is never used would otherwise keep it for ever. The file lies in the Agent's runtime
//! directory, which goes when the Agent stops.

use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use crate::methods::pin::PinVerifier;
use crate::pinlock::service::PinLockService;

/// Where the login screen's layer looks.
pub const LOGIN_LINE: &str = "/run/linuxhello/login.conf";

/// What the login screen is told. These are all the things that the file ever says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Says {
    /// The PIN is needed first, and it is taken.
    PinFirst,
    /// The PIN is needed first, and nobody's is taken, by the pause or their own lock: only the account
    /// password works.
    PinPaused,
}

impl Says {
    /// The whole file, in the format of Qt's settings.
    fn file(self) -> &'static str {
        match self {
            Self::PinFirst => "[General]\npin-first=true\n",
            Self::PinPaused => "[General]\npin-paused=true\n",
        }
    }
}

/// What is known about the file.
#[derive(Default)]
struct Known {
    /// Whether a right PIN was typed.
    typed: bool,
    /// What was written last, so that the file is written only when that changes; also when writing failed,
    /// so that the journal says it once.
    last: Option<Says>,
}

/// The file, and whether a PIN was typed since the Agent started.
pub struct LoginLine {
    /// Where the file is.
    path: PathBuf,
    /// Held while the file is changed, so that a slow look at the readers or at the TPM cannot bring the line
    /// back (`a_pin_typed_while_the_agent_still_looks_leaves_no_line`).
    known: Mutex<Known>,
}

impl LoginLine {
    /// The line in the file at `path`.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            known: Mutex::default(),
        }
    }

    /// Writes what the file `says`, and removes it for `None`. A file that cannot be written is said in the
    /// journal and stops nothing (`a_line_that_cannot_be_written_stops_nothing`). Whether a line may still be
    /// needed: `false` once a right PIN was typed.
    pub fn settle(&self, says: Option<Says>) -> bool {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let says = says.filter(|_| !known.typed);
        match says {
            None => self.remove(),
            Some(_) if says == known.last => {}
            Some(new) => {
                let everyone_reads = std::fs::Permissions::from_mode(0o644);
                let written = std::fs::write(&self.path, new.file())
                    .and_then(|()| std::fs::set_permissions(&self.path, everyone_reads));
                if let Err(error) = written {
                    eprintln!(
                        "linuxhello-agent: the login screen's line cannot be written: {error}"
                    );
                }
            }
        }
        known.last = says;
        !known.typed
    }

    /// Says that the PIN is needed first, or nothing, and whether to [`follow`](Self::follow) from there.
    ///
    /// `sensor` is whether somebody with a PIN has a finger or a face. It is asked again after `chip`, which waits
    /// until the security chip answers, because a reader may not be there yet at the first look. `typed` is whether
    /// one of them has typed the PIN since the start; only the chip knows it. `fresh` is whether the computer itself
    /// has just started ([`just_started`]): only then does the line come before the chip answers, with `locked` for
    /// what the Agent's own file says of the PIN.
    pub fn begin(
        &self,
        fresh: bool,
        sensor: impl Fn() -> bool,
        locked: impl Fn() -> bool,
        chip: impl Fn(),
        typed: impl Fn() -> bool,
    ) -> bool {
        let early = fresh && sensor();
        if early {
            self.settle(Some(if locked() {
                Says::PinPaused
            } else {
                Says::PinFirst
            }));
        }
        chip();
        let needed = !typed() && (early || sensor());
        if !needed {
            self.settle(None);
        }
        needed
    }

    /// Keeps the line true until the first right PIN: asks `paused` whether the PIN is paused, settles the
    /// file, and does so again after each `wait`.
    pub fn follow(&self, paused: impl Fn() -> bool, wait: impl Fn()) {
        loop {
            let says = if paused() {
                Says::PinPaused
            } else {
                Says::PinFirst
            };
            if !self.settle(Some(says)) {
                return;
            }
            wait();
        }
    }

    /// A right PIN was typed: the line goes and does not come back.
    pub fn pin_typed(&self) {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.typed = true;
        self.remove();
    }

    /// Removes the file; one that is not there is fine.
    fn remove(&self) {
        match std::fs::remove_file(&self.path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                eprintln!("linuxhello-agent: the login screen's line cannot be removed: {error}");
            }
            _ => {}
        }
    }
}

/// How long after the start of the computer an Agent that starts belongs to that start.
const FRESH: Duration = Duration::from_secs(60);

/// Whether the computer has just started, `since_boot` ago: nobody can have typed a PIN before this Agent then. An
/// Agent that starts later was restarted, and asks the chip first.
pub fn just_started(since_boot: Duration) -> bool {
    since_boot < FRESH
}

/// Whether a PIN of `uid` would be refused unread at the time `now`, in seconds since the Unix epoch: `lock`
/// holds the account's own lock, or cannot be trusted, or the TPM behind `verifier` pauses the PIN. It only
/// looks: no try is counted and the lockout file stays as it is (`looking_at_the_lock_counts_nothing`).
pub fn pin_refused(uid: u32, lock: &PinLockService, verifier: &dyn PinVerifier, now: u64) -> bool {
    lock.check(uid, now).is_err() || verifier.held_back_for(uid).is_some()
}

/// Whether the login screen should say that the PIN is paused: `held_back` holds for every one of the
/// `holders` ([`pin_refused`]). Whoever ended the pause with the account password has a PIN that works, and a
/// line that names nobody must not hide it (`one_pin_that_works_is_asked_for`).
pub fn pin_paused(holders: &[u32], held_back: impl Fn(u32) -> bool) -> bool {
    !holders.is_empty() && holders.iter().all(|uid| held_back(*uid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::methods::pin::VerifyError;
    use crate::pinlock::service::Limits;
    use crate::pinlock::store::PinLockFile;
    use crate::pinlock::Pause;

    /// A line in a directory of its own.
    fn line() -> (tempfile::TempDir, PathBuf, LoginLine) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("login.conf");
        let line = LoginLine::new(&path);
        (dir, path, line)
    }

    #[test]
    fn the_line_is_there_until_the_first_right_pin() {
        let (_dir, path, line) = line();
        line.settle(Some(Says::PinFirst));
        assert!(path.exists());
        line.pin_typed();
        assert!(!path.exists());
        line.pin_typed();
    }

    #[test]
    fn the_file_names_nobody() {
        let (_dir, path, line) = line();
        for (says, file) in [
            (Says::PinFirst, "[General]\npin-first=true\n"),
            (Says::PinPaused, "[General]\npin-paused=true\n"),
        ] {
            line.settle(Some(says));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), file);
        }
    }

    /// The files that the login screen finds while the line follows the pauses `paused`, one look each; the
    /// right PIN is typed after the last look.
    fn followed(paused: &[bool]) -> Vec<String> {
        let (_dir, path, line) = line();
        let seen = std::cell::RefCell::new(Vec::new());
        line.follow(
            || paused.get(seen.borrow().len()).copied().unwrap_or(false),
            || {
                let file = std::fs::read_to_string(&path).unwrap();
                seen.borrow_mut().push(file);
                if seen.borrow().len() == paused.len() {
                    line.pin_typed();
                }
            },
        );
        assert!(!path.exists(), "the right PIN takes the line away");
        seen.into_inner()
    }

    #[test]
    fn a_paused_pin_is_not_asked_for() {
        assert_eq!(followed(&[true]), [Says::PinPaused.file()]);
    }

    #[test]
    fn one_pin_that_works_is_asked_for() {
        assert!(pin_paused(&[1000, 1001], |_| true));
        assert!(!pin_paused(&[1000, 1001], |uid| uid == 1001));
        assert!(!pin_paused(&[], |_| true));
    }

    /// A TPM that pauses no PIN.
    struct NoPause;

    impl PinVerifier for NoPause {
        fn available(&self, _uid: u32) -> bool {
            true
        }
        fn verify(&self, _uid: u32, _pin: &[u8]) -> Result<bool, VerifyError> {
            unreachable!("the line never checks a PIN")
        }
    }

    /// The PIN lock in the file `pinlock.toml` of `dir`: two wrong PINs lock an account for a minute.
    fn lock_in(dir: &std::path::Path) -> PinLockService {
        let me = rustix::process::getuid().as_raw();
        let limits = Limits {
            max_attempts: 2,
            lockout_secs: 60,
            max_lockout_secs: 3600,
        };
        PinLockService::start(PinLockFile::new(dir.join("pinlock.toml"), me), limits)
    }

    /// The PIN lock of [`lock_in`], after the account 1000 typed two wrong PINs at the second 1000 and the
    /// Agent was started again.
    fn locked_at_1000(dir: &std::path::Path) -> PinLockService {
        let before = lock_in(dir);
        before.record_failure(1000, 1000).unwrap();
        before.record_failure(1000, 1000).unwrap();
        before.stop();
        lock_in(dir)
    }

    #[test]
    fn a_locked_pin_is_not_asked_for() {
        let dir = crate::private_tempdir();
        let lock = locked_at_1000(dir.path());
        let refused = |now| pin_paused(&[1000], |uid| pin_refused(uid, &lock, &NoPause, now));
        assert!(refused(1000));
        assert!(refused(1059));
        assert!(!refused(1060), "the lock ended by itself");
        lock.end_early(1000, 1010, Pause::Off, true).unwrap();
        assert!(!refused(1010), "the account password ended the lock");
    }

    #[test]
    fn a_locked_pin_does_not_hide_one_that_works() {
        let dir = crate::private_tempdir();
        let lock = locked_at_1000(dir.path());
        assert!(!pin_paused(&[1000, 1001], |uid| pin_refused(
            uid, &lock, &NoPause, 1000
        )));
    }

    #[test]
    fn looking_at_the_lock_counts_nothing() {
        let dir = crate::private_tempdir();
        let lock = locked_at_1000(dir.path());
        let file = dir.path().join("pinlock.toml");
        let before = std::fs::read(&file).unwrap();
        for _ in 0..5 {
            assert!(pin_refused(1000, &lock, &NoPause, 1000));
            assert!(!pin_refused(1001, &lock, &NoPause, 1000));
        }
        lock.stop();
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }

    #[test]
    fn a_lockout_file_that_cannot_be_trusted_asks_for_no_pin() {
        let dir = crate::private_tempdir();
        std::fs::write(dir.path().join("pinlock.toml"), "not a lockout file").unwrap();
        assert!(pin_refused(1000, &lock_in(dir.path()), &NoPause, 1000));
    }

    #[test]
    fn the_line_follows_the_pause() {
        assert_eq!(
            followed(&[true, false, true, true]),
            [
                Says::PinPaused,
                Says::PinFirst,
                Says::PinPaused,
                Says::PinPaused
            ]
            .map(Says::file)
        );
    }

    #[test]
    fn the_login_screens_account_can_read_it_and_not_write_it() {
        let (_dir, path, line) = line();
        line.settle(Some(Says::PinFirst));
        let mode = std::fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644);
    }

    #[test]
    fn a_pin_typed_while_the_agent_still_looks_leaves_no_line() {
        let (_dir, path, line) = line();
        line.pin_typed();
        line.settle(Some(Says::PinFirst));
        assert!(!path.exists());
    }

    #[test]
    fn a_pin_typed_before_the_agent_restarted_leaves_no_line() {
        let (_dir, path, line) = line();
        std::fs::write(&path, Says::PinFirst.file()).unwrap();
        let before = || assert!(path.exists(), "nothing is decided before the chip answers");
        assert!(!line.begin(false, || true, || false, before, || true));
        assert!(!path.exists());
    }

    /// The chip of a real computer may need longer than a person needs to sign in.
    #[test]
    fn the_line_does_not_wait_for_a_slow_chip() {
        let (_dir, path, line) = line();
        let says = || std::fs::read_to_string(&path).ok();
        let at_once = || assert_eq!(says().as_deref(), Some(Says::PinFirst.file()));
        assert!(line.begin(true, || true, || false, at_once, || false));
        // The chip knows better: the line goes.
        assert!(!line.begin(true, || true, || false, at_once, || true));
        assert_eq!(says(), None);
    }

    #[test]
    fn before_the_chip_answers_a_locked_pin_is_not_asked_for_either() {
        let (_dir, path, line) = line();
        let at_once = || {
            let says = std::fs::read_to_string(&path).unwrap();
            assert_eq!(says, Says::PinPaused.file());
        };
        assert!(line.begin(true, || true, || true, at_once, || false));
    }

    #[test]
    fn a_right_pin_while_the_chip_is_awaited_leaves_no_line() {
        let (_dir, path, line) = line();
        line.begin(true, || true, || false, || line.pin_typed(), || false);
        assert!(!line.settle(Some(Says::PinFirst)));
        assert!(!path.exists());
    }

    #[test]
    fn a_reader_that_comes_late_is_still_seen() {
        let (_dir, path, line) = line();
        let there = std::cell::Cell::new(false);
        assert!(line.begin(true, || there.get(), || false, || there.set(true), || false));
        assert!(!path.exists(), "what follows writes it");
    }

    #[test]
    fn only_a_start_of_the_computer_itself_is_fresh() {
        assert!(just_started(Duration::from_secs(7)));
        assert!(!just_started(Duration::from_secs(3600)));
    }

    #[test]
    fn without_a_finger_or_a_face_there_is_no_line() {
        let (_dir, path, line) = line();
        for fresh in [true, false] {
            let nothing = || assert!(!path.exists());
            assert!(!line.begin(fresh, || false, || false, nothing, || false));
            assert!(!path.exists());
        }
    }

    #[test]
    fn a_line_that_cannot_be_written_stops_nothing() {
        let (dir, _, _) = line();
        let line = LoginLine::new(dir.path().join("missing/login.conf"));
        line.settle(Some(Says::PinFirst));
        line.pin_typed();
    }
}
