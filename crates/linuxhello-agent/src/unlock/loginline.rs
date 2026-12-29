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
//! line goes (`the_line_follows_the_pause`).
//!
//! The line goes with the first right PIN of anyone (`the_line_is_there_until_the_first_right_pin`):
//! an account that is never used would otherwise keep it for ever. The file lies in the Agent's runtime
//! directory, which goes when the Agent stops.

use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// Where the login screen's layer looks.
pub const LOGIN_LINE: &str = "/run/linuxhello/login.conf";

/// What the login screen is told. These are all the things that the file ever says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Says {
    /// The PIN is needed first, and it is taken.
    PinFirst,
    /// The PIN is needed first, and nobody's is taken: only the account password works.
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

/// Whether the login screen should say that the PIN is needed first: none of the `holders` of a PIN has
/// typed it since the start, by `typed`, and for one of them a finger or the face would otherwise count,
/// by `sensor`. The readers are asked last, because that takes longer.
pub fn pin_needed_first(
    holders: &[u32],
    typed: impl Fn(u32) -> bool,
    sensor: impl Fn(u32) -> bool,
) -> bool {
    !holders.iter().any(|uid| typed(*uid)) && holders.iter().any(|uid| sensor(*uid))
}

/// Whether the login screen should say that the PIN is paused: `held_back` holds for every one of the
/// `holders`. Whoever ended the pause with the account password has a PIN that works, and a line that names
/// nobody must not hide it (`one_pin_that_works_is_asked_for`).
pub fn pin_paused(holders: &[u32], held_back: impl Fn(u32) -> bool) -> bool {
    !holders.is_empty() && holders.iter().all(|uid| held_back(*uid))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // 1001 typed it, 1000 did not.
        assert!(!pin_needed_first(
            &[1000, 1001],
            |uid| uid == 1001,
            |_| true
        ));
        let (_dir, path, line) = line();
        std::fs::write(&path, Says::PinFirst.file()).unwrap();
        line.settle(None);
        assert!(!path.exists());
    }

    #[test]
    fn without_a_finger_or_a_face_there_is_no_line() {
        assert!(!pin_needed_first(&[1000], |_| false, |_| false));
        assert!(!pin_needed_first(&[], |_| false, |_| true));
        assert!(pin_needed_first(
            &[1000, 1001],
            |_| false,
            |uid| uid == 1001
        ));
    }

    #[test]
    fn a_line_that_cannot_be_written_stops_nothing() {
        let (dir, _, _) = line();
        let line = LoginLine::new(dir.path().join("missing/login.conf"));
        line.settle(Some(Says::PinFirst));
        line.pin_typed();
    }
}
