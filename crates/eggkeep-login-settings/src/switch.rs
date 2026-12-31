//! Says whether Eggkeep's own login screen is the one this computer shows, and has systemd turn it on or off.
//!
//! This service may change nothing in `/etc` itself. The two steps are units of systemd with fixed commands, `ON_UNIT`
//! and `OFF_UNIT`, and a polkit rule lets the account of this service start these two and no other (ADR-0039).
//!
//! C4 component: `loginSwitch`

use std::path::{Path, PathBuf};
use std::time::Duration;

use zbus::{Connection, Proxy};

/// The unit that puts Eggkeep's login screen in the place of the one in use.
pub const ON_UNIT: &str = "eggkeep-login-screen-on.service";
/// The unit that brings the earlier login screen back.
pub const OFF_UNIT: &str = "eggkeep-login-screen-off.service";

/// How long the step may take before the caller is told that it failed.
const STEP_LIMIT: Duration = Duration::from_secs(20);
/// The wait between two looks at the files.
const LOOK_AGAIN: Duration = Duration::from_millis(200);

/// The files that say which login screen is shown.
#[derive(Clone, Debug)]
pub struct Files {
    /// systemd's link to the service that shows the login screen.
    pub display_manager: PathBuf,
    /// greetd's settings, in which the command `eggkeep-greetd` writes what greetd shows.
    pub greetd: PathBuf,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            display_manager: "/etc/systemd/system/display-manager.service".into(),
            greetd: "/etc/greetd/config.toml".into(),
        }
    }
}

impl Files {
    /// Whether the computer shows Eggkeep's login screen from its next start on: greetd is the login service, and
    /// `eggkeep-greetd` has changed what it shows (`both_places_must_say_so`).
    #[must_use]
    pub fn is_on(&self) -> bool {
        let shows = std::fs::read_link(&self.display_manager).ok();
        let by_greetd =
            shows.as_deref().and_then(Path::file_name) == Some("greetd.service".as_ref());
        by_greetd
            && std::fs::read_to_string(&self.greetd).is_ok_and(|text| {
                text.lines()
                    .any(|line| line.starts_with("# eggkeep, was: "))
            })
    }
}

/// Has systemd on `connection` turn the login screen `on` or off, and waits until the files say so.
/// Returns whether they did.
///
/// # Errors
///
/// Any error of the call, such as systemd's no.
pub async fn turn(connection: &Connection, files: &Files, on: bool) -> zbus::Result<bool> {
    let systemd = Proxy::new(
        connection,
        "org.freedesktop.systemd1",
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
    )
    .await?;
    let unit = if on { ON_UNIT } else { OFF_UNIT };
    systemd.call_method("StartUnit", &(unit, "replace")).await?;
    let mut waited = Duration::ZERO;
    while files.is_on() != on {
        if waited >= STEP_LIMIT {
            return Ok(false);
        }
        async_io::Timer::after(LOOK_AGAIN).await;
        waited += LOOK_AGAIN;
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
