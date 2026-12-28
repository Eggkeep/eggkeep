//! The file that tells SDDM's login screen that the PIN is needed first (ADR-0016, amendment of
//! 2026-12-28; #859).
//!
//! In plain words: after a start of the computer a finger and the face count only once the PIN was typed.
//! The login screen cannot ask the Agent about it, because it opens a sign-in only after Enter. So the
//! Agent keeps a small file while that is so, and the layer over the login screen's theme reads it when
//! the screen opens. The file holds one fixed setting and names nobody (`the_file_names_nobody`); the
//! words that people read are in the theme, so nothing that writes the file chooses them.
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

/// All that the file ever says, in the format of Qt's settings.
const PIN_FIRST: &str = "[General]\npin-first=true\n";

/// The file, and whether a PIN was typed since the Agent started.
pub struct LoginLine {
    /// Where the file is.
    path: PathBuf,
    /// Whether a right PIN was typed. Held while the file is changed, so that a slow look at the readers
    /// cannot bring the line back (`a_pin_typed_while_the_agent_still_looks_leaves_no_line`).
    typed: Mutex<bool>,
}

impl LoginLine {
    /// The line in the file at `path`.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            typed: Mutex::new(false),
        }
    }

    /// Writes the file when the PIN is needed first, and removes it otherwise. A file that cannot be
    /// written is said in the journal and stops nothing (`a_line_that_cannot_be_written_stops_nothing`).
    pub fn settle(&self, needed: bool) {
        let typed = self.typed.lock().unwrap_or_else(PoisonError::into_inner);
        if needed && !*typed {
            let everyone_reads = std::fs::Permissions::from_mode(0o644);
            let written = std::fs::write(&self.path, PIN_FIRST)
                .and_then(|()| std::fs::set_permissions(&self.path, everyone_reads));
            if let Err(error) = written {
                eprintln!("linuxhello-agent: the login screen's line cannot be written: {error}");
            }
        } else {
            self.remove();
        }
    }

    /// A right PIN was typed: the line goes and does not come back.
    pub fn pin_typed(&self) {
        *self.typed.lock().unwrap_or_else(PoisonError::into_inner) = true;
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
        line.settle(true);
        assert!(path.exists());
        line.pin_typed();
        assert!(!path.exists());
        line.pin_typed();
    }

    #[test]
    fn the_file_names_nobody() {
        let (_dir, path, line) = line();
        line.settle(true);
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "[General]\npin-first=true\n"
        );
    }

    #[test]
    fn the_login_screens_account_can_read_it_and_not_write_it() {
        let (_dir, path, line) = line();
        line.settle(true);
        let mode = std::fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644);
    }

    #[test]
    fn a_pin_typed_while_the_agent_still_looks_leaves_no_line() {
        let (_dir, path, line) = line();
        line.pin_typed();
        line.settle(true);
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
        std::fs::write(&path, PIN_FIRST).unwrap();
        line.settle(false);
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
        line.settle(true);
        line.pin_typed();
    }
}
