//! Lets the TPM forget a wrong PIN after ten minutes, where nobody else has taken charge of its
//! settings (ADR-0036).
//!
//! The TPM counts wrong tries for the whole computer and forgets one after a time of its own, on some
//! computers after two hours. Whoever knows its administration password (`lockoutAuth`) may change that
//! time. While none is set, the empty password does; once one is set, a wrong try would block the
//! administration of the TPM for a long time, so then nothing is sent at all.
//!
//! TEMPORARY, the command itself: tss-esapi 7.x has no `TPM2_DictionaryAttackParameters`, so this module
//! writes its 39 bytes. When tss-esapi has the command, its call replaces `command` and `send`.
//!
//! C4 component: `tpmKeys` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

use std::io::{Read, Write};

use crate::keys::{Tpm, TpmError};
use crate::wire::TpmLimits;

/// The longest time, in seconds, that the TPM should take to forget one wrong try. Windows sets the same.
pub const TEN_MINUTES: u32 = 600;

/// What [`shorten`] found or did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The TPM took this many seconds to forget a wrong try, and takes ten minutes now.
    Shortened(u32),
    /// The TPM forgets a wrong try within ten minutes already. Nothing was changed.
    ShortEnough,
    /// Somebody has set the administration password of the TPM. Nothing was sent to it.
    ManagedByAnother,
}

/// Sets the time to ten minutes when the TPM takes longer and has no administration password. The number of
/// tries and the time for the administration password are written back as they were. `connect` opens a
/// connection of its own to the same TPM, and is called only when there is something to change.
///
/// # Errors
///
/// A sentence for the log: the TPM did not answer, refused the change or did not keep it.
pub fn shorten<C: Read + Write>(
    tpm: &mut Tpm,
    connect: impl FnOnce() -> std::io::Result<C>,
) -> Result<Outcome, String> {
    let unread = |e: TpmError| format!("its settings cannot be read: {e:?}");
    let before = tpm.limits().map_err(unread)?;
    if before.interval_secs <= TEN_MINUTES {
        return Ok(Outcome::ShortEnough);
    }
    if tpm.has_administration_password().map_err(unread)? {
        return Ok(Outcome::ManagedByAnother);
    }
    let mut connection = connect().map_err(|e| format!("it cannot be opened: {e}"))?;
    send(&mut connection, &command(&before))?;
    // The TPM may serve one connection at a time, and the next question goes over the other one.
    drop(connection);
    let after = tpm.limits().map_err(unread)?;
    if after.interval_secs != TEN_MINUTES {
        return Err(format!(
            "it still takes {} seconds after the change",
            after.interval_secs
        ));
    }
    Ok(Outcome::Shortened(before.interval_secs))
}

/// `TPM2_DictionaryAttackParameters` with the empty administration password: the settings of `limits`, but
/// ten minutes to forget a try (TPM 2.0 Library, part 3).
fn command(limits: &TpmLimits) -> Vec<u8> {
    /// `TPM_ST_SESSIONS`: an authorisation follows the handle.
    const TAG: u16 = 0x8002;
    /// The length of the whole command.
    const SIZE: u32 = 39;
    /// `TPM_CC_DictionaryAttackParameters`.
    const CODE: u32 = 0x0000_013a;
    /// `TPM_RH_LOCKOUT`.
    const LOCKOUT: u32 = 0x4000_000a;
    /// `TPM_RS_PW`: the authorisation is a password.
    const PASSWORD: u32 = 0x4000_0009;
    /// An empty nonce, no session attributes and an empty password.
    const EMPTY: [u8; 5] = [0; 5];

    let mut bytes = Vec::with_capacity(39);
    bytes.extend(TAG.to_be_bytes());
    bytes.extend(SIZE.to_be_bytes());
    bytes.extend(CODE.to_be_bytes());
    bytes.extend(LOCKOUT.to_be_bytes());
    // The length of the authorisation: the password handle and the empty rest.
    bytes.extend(9_u32.to_be_bytes());
    bytes.extend(PASSWORD.to_be_bytes());
    bytes.extend(EMPTY);
    for value in [limits.max_tries, TEN_MINUTES, limits.recovery_secs] {
        bytes.extend(value.to_be_bytes());
    }
    bytes
}

/// Sends `command` in one write, as the kernel's device wants it, and reads whether the TPM did it.
fn send(connection: &mut (impl Read + Write), command: &[u8]) -> Result<(), String> {
    connection
        .write_all(command)
        .map_err(|e| format!("the change cannot be sent: {e}"))?;
    let mut answer = [0; 4096];
    let length = connection
        .read(&mut answer)
        .map_err(|e| format!("it did not answer the change: {e}"))?;
    match answer.get(..length).and_then(|a| a.get(6..10)) {
        Some([0, 0, 0, 0]) => Ok(()),
        Some(code) => Err(format!(
            "it refused the change (code 0x{:08x})",
            code.iter()
                .fold(0_u32, |all, byte| all << 8 | u32::from(*byte))
        )),
        None => Err("its answer to the change is too short".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_the_one_of_the_specification() {
        let limits = TpmLimits {
            counted: 5,
            max_tries: 32,
            interval_secs: 7200,
            recovery_secs: 86_400,
        };
        let bytes = command(&limits);
        assert_eq!(bytes.len(), 39);
        assert_eq!(
            bytes,
            [
                0x80, 0x02, 0, 0, 0, 39, 0, 0, 0x01, 0x3a, 0x40, 0, 0, 0x0a, 0, 0, 0, 9, 0x40, 0,
                0, 0x09, 0, 0, 0, 0, 0, 0, 0, 0, 32, 0, 0, 0x02, 0x58, 0, 0x01, 0x51, 0x80
            ]
        );
    }

    /// A connection that takes everything and gives one answer.
    struct Answers(&'static [u8]);

    impl Read for Answers {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(buffer)
        }
    }

    impl Write for Answers {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn only_a_success_of_the_tpm_counts_as_one() {
        let answer = |bytes| send(&mut Answers(bytes), b"command");
        assert_eq!(answer(&[0x80, 0x01, 0, 0, 0, 10, 0, 0, 0, 0]), Ok(()));
        let refused = answer(&[0x80, 0x01, 0, 0, 0, 10, 0, 0, 0x09, 0xa2]).unwrap_err();
        assert!(refused.contains("0x000009a2"), "{refused}");
        assert!(answer(&[0x80, 0x01, 0, 0]).is_err());
        assert!(answer(&[]).is_err());
    }
}
