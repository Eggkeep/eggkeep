//! The Agent's PIN service for the tests of calls that ask for the PIN first: a real PIN socket and PIN lock, a caller
//! who has a PIN, and a verifier for which `1234` is the right one.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use linuxhello_agent::bus::{Extras, PinChange};
use linuxhello_agent::methods::pin::enrol::PinEnrolment;
use linuxhello_agent::methods::pin::tpm::EnrolError;
use linuxhello_agent::methods::pin::{PinInbox, PinVerifier, VerifyError};
use linuxhello_agent::pinlock::service::{Limits, PinLockService};
use linuxhello_agent::pinlock::store::PinLockFile;
use linuxhello_agent::pinsocket::PinSocket;

use super::my_uid;

/// PIN records in which everybody has a PIN, and none can be set or changed.
struct EverybodyHasOne;

impl PinEnrolment for EverybodyHasOne {
    fn has_pin(&self, _uid: u32) -> bool {
        true
    }
    fn tpm_is_software(&self) -> Option<bool> {
        Some(false)
    }
    fn set(&self, _uid: u32, _pin: &[u8]) -> Result<(), EnrolError> {
        Err(EnrolError::WrongPin)
    }
    fn change(&self, _uid: u32, _old: &[u8], _new: &[u8], _h: u32) -> Result<(), EnrolError> {
        Err(EnrolError::WrongPin)
    }
    fn forget(&self, _uid: u32) -> Result<(), EnrolError> {
        Ok(())
    }
}

/// A verifier that says whether the PIN is `1234`.
struct Right1234;

impl PinVerifier for Right1234 {
    fn available(&self, _uid: u32) -> bool {
        true
    }
    fn verify(&self, _uid: u32, pin: &[u8]) -> Result<bool, VerifyError> {
        Ok(pin == b"1234")
    }
}

/// A directory only the caller may enter, as the PIN socket wants.
pub fn private_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir()
        .unwrap()
}

/// The PIN service in `dir`, where three wrong PINs lock the PIN, and the path of its socket.
pub fn pin_extras(dir: &Path) -> (Extras, PathBuf) {
    let path = dir.join("pin.sock");
    let socket = Arc::new(PinSocket::bind(&path, my_uid()).unwrap());
    let inbox = Arc::new(PinInbox::default());
    let sink = Arc::clone(&inbox);
    PinSocket::serve_forever(Arc::clone(&socket), move |s| {
        sink.deliver_to(&s.target, s.pin);
    });
    let limits = Limits {
        max_attempts: 3,
        lockout_secs: 600,
        max_lockout_secs: 86_400,
    };
    let file = PinLockFile::new(dir.join("pinlock.toml"), my_uid());
    let extras = Extras {
        pin_socket: Some(socket),
        pin_lock: Some(Arc::new(PinLockService::start(file, limits))),
        pin_change: Some(PinChange {
            inbox,
            enrolment: Arc::new(EverybodyHasOne),
        }),
        pin_verifier: Some(Arc::new(Right1234)),
        ..Extras::default()
    };
    (extras, path)
}

/// Sends one frame carrying `pin` on the PIN socket and returns the reply byte.
pub fn send_pin(path: &Path, pin: &[u8]) -> u8 {
    let mut stream = UnixStream::connect(path).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut bytes = u16::try_from(pin.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(pin);
    drop(stream.write_all(&bytes));
    drop(stream.shutdown(std::net::Shutdown::Write));
    let mut reply = [9_u8; 1];
    stream.read_exact(&mut reply).expect("one byte of reply");
    reply[0]
}
