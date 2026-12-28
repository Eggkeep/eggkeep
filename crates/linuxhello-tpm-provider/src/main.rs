//! linuxhello-tpm-provider: the daemon that does the TPM commands for the Agent.
//!
//! It opens the TPM (`/dev/tpmrm0`, the kernel's resource manager), listens on
//! `/run/linuxhello-tpm/tpm.sock` and serves one request per connection, only from the user the Agent
//! runs as (`linuxhello`, looked up in `/etc/passwd`). It keeps no key and no state of its own; see
//! the library for what it does and refuses. A TPM that is missing or a socket that cannot be bound is
//! an error and the daemon exits, so its unit restarts it and the Agent sees a provider that does not
//! answer, which is never a wrong PIN. It also exits when the TPM has failed several requests in a
//! row (a lost primary handle, which nothing inside the process repairs), and, like the Agent, it
//! refuses to start unless its AppArmor profile enforces it and marks itself not dumpable
//! (P-24, review finding R-29, #371).
//!
//! C4 container: `tpmProvider` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

#![forbid(unsafe_code)]

use std::path::Path;
use std::process::ExitCode;

use linuxhello_dbus::notify::{watchdog_interval, Notifier, WATCHDOG};
use linuxhello_tpm_provider::forget::{self, Outcome};
use linuxhello_tpm_provider::keys::Tpm;
use linuxhello_tpm_provider::server::watchdog;
use linuxhello_tpm_provider::server::{ids_of, Server};

/// The socket the Agent connects to, in the runtime directory the unit creates.
const SOCKET: &str = "/run/linuxhello-tpm/tpm.sock";

/// The account the Agent runs as: the only user the provider serves.
const AGENT_USER: &str = "linuxhello";

/// The TPM: the kernel's resource manager, which shares the chip safely between processes.
const TPM: &str = "device:/dev/tpmrm0";

/// The same device as a file, for the one command that tss-esapi does not have ([`forget`]).
const TPM_FILE: &str = "/dev/tpmrm0";

/// The setting of an administrator who wants the TPM to keep its own time to forget a wrong PIN: `yes`, in
/// the environment of the unit (ADR-0036).
const KEEP_TIME: &str = "LINUXHELLO_KEEP_TPM_LOCKOUT_TIME";

/// The AppArmor profile the provider must run under.
const PROFILE: &str = "linuxhello-tpm-provider";

/// Whether `label`, the text of a label file, says the provider's profile enforces this process:
/// `linuxhello-tpm-provider (enforce)`, or a stack of it with `unconfined`, as Ubuntu 26.04 starts
/// the unit. A complain-mode or mixed label, another profile, a child profile and `unconfined`
/// alone do not count (`only_the_providers_profile_in_enforce_mode_counts`, P-24).
fn enforced(label: &str) -> bool {
    linuxhello_dbus::confinement::enforced(label, PROFILE)
}

/// Before anything holds a secret: makes the process not dumpable, so that neither a core file nor
/// another process of the provider's user can read its memory, and refuses to run unless the
/// provider's AppArmor profile enforces it. The unit checks the profile too, before the start; this
/// check also covers a start outside the unit (AGENTS.md invariant 3).
///
/// # Errors
///
/// The reason the provider must not run, for its standard error.
fn guard() -> Result<(), String> {
    rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable)
        .map_err(|e| format!("cannot mark the process not dumpable: {e}"))?;
    match linuxhello_dbus::confinement::own_label() {
        Some(label) if enforced(&label) => Ok(()),
        label => Err(format!(
            "refusing to start: the AppArmor profile {PROFILE} does not enforce this process (its label is {:?})",
            label.as_deref().map_or("unknown", |l| l.trim_end_matches(['\n', '\0']))
        )),
    }
}

/// Under a unit with `WatchdogSec=`, starts the thread that tells systemd the provider is alive, and
/// only while it is not stuck in one request (R-29, #371). Without a watchdog it starts nothing.
fn start_watchdog(server: &Server) {
    let (Some(notifier), Some(interval)) = (Notifier::from_env(), watchdog_interval()) else {
        return;
    };
    let busy = server.busy();
    std::thread::spawn(move || loop {
        if watchdog::should_ping(&busy) {
            if let Err(error) = notifier.send(WATCHDOG) {
                eprintln!("linuxhello-tpm-provider: the watchdog ping failed: {error}");
            }
        }
        std::thread::sleep(interval);
    });
}

/// Whether the value of [`KEEP_TIME`] asks to leave the time of the TPM alone. Any value but an empty one or
/// `no` does, so that a misspelt `yes` never changes the TPM (`only_no_or_nothing_lets_the_time_change`).
fn keeps_time(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| !v.is_empty() && v != "no")
}

/// Lets the TPM forget a wrong PIN after ten minutes, where its settings are free, and says in the log what
/// was done. A failure is said too and stops nothing: PINs work with any time.
fn shorten_time_to_forget(tpm: &mut Tpm) {
    if keeps_time(std::env::var_os(KEEP_TIME).as_deref()) {
        eprintln!("linuxhello-tpm-provider: the TPM keeps its own time to forget a wrong PIN ({KEEP_TIME})");
        return;
    }
    let connect = || {
        std::fs::File::options()
            .read(true)
            .write(true)
            .open(TPM_FILE)
    };
    match forget::shorten(tpm, connect) {
        Ok(Outcome::Shortened(before)) => eprintln!(
            "linuxhello-tpm-provider: the TPM now forgets a wrong PIN after 10 minutes, for every program that uses it; before it took {before} seconds"
        ),
        Ok(Outcome::ManagedByAnother) => eprintln!(
            "linuxhello-tpm-provider: the TPM has an administration password, so its time to forget a wrong PIN stays as it is"
        ),
        Ok(Outcome::ShortEnough) => {}
        Err(reason) => eprintln!(
            "linuxhello-tpm-provider: the TPM's time to forget a wrong PIN stays as it is: {reason}"
        ),
    }
}

/// Starts the server and returns only when starting fails or the TPM has failed for good.
fn run() -> Result<(), String> {
    let passwd = std::fs::read_to_string("/etc/passwd").map_err(|e| format!("/etc/passwd: {e}"))?;
    let (agent_uid, agent_gid) =
        ids_of(AGENT_USER, &passwd).ok_or_else(|| format!("no account named {AGENT_USER}"))?;
    let own = rustix::process::getuid().as_raw();
    let mut tpm = Tpm::open(TPM).map_err(|e| format!("the TPM is not available: {e:?}"))?;
    shorten_time_to_forget(&mut tpm);
    let server = Server::bind(Path::new(SOCKET), own, agent_uid, agent_gid, tpm)
        .map_err(|e| format!("the socket cannot be bound: {e}"))?;
    start_watchdog(&server);
    // Returns only when the TPM has failed request after request: the unit starts a new process.
    Err(server.serve_forever())
}

fn main() -> ExitCode {
    if let Err(reason) = guard().and_then(|()| run()) {
        eprintln!("linuxhello-tpm-provider: {reason}");
    }
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::{enforced, keeps_time};

    #[test]
    fn only_no_or_nothing_lets_the_time_change() {
        assert!(!keeps_time(None));
        for (value, keeps) in [("", false), ("no", false), ("yes", true), ("Yes ", true)] {
            assert_eq!(keeps_time(Some(value.as_ref())), keeps, "{value:?}");
        }
    }

    #[test]
    fn only_the_providers_profile_in_enforce_mode_counts() {
        assert!(enforced("linuxhello-tpm-provider (enforce)\n"));
        assert!(enforced("linuxhello-tpm-provider//&unconfined (enforce)\n"));
        for label in [
            "",
            "unconfined",
            "linuxhello-tpm-provider (complain)\n",
            "linuxhello-agent (enforce)\n",
            "linuxhello-tpm-provider//child (enforce)\n",
            "linuxhello-tpm-provider//&other (enforce)\n",
            "linuxhello-tpm-provider//&unconfined (mixed)\n",
            "linuxhello-tpm-provider (enforce) extra",
        ] {
            assert!(!enforced(label), "{label:?}");
        }
    }
}
