//! The program `eggkeep-login-settings`: refuses to run unless its AppArmor profile enforces it, then serves
//! `io.github.Eggkeep.LoginScreen1` on the system bus and ends a minute after the last call (ADR-0039).
//!
//! C4 container: `loginSettings`

#![forbid(unsafe_code)]

use std::process::ExitCode;
use std::time::Duration;

use eggkeep_dbus::confinement::{enforced, own_label};
use eggkeep_login_settings::api::{serve, Activity, BUS_NAME};
use eggkeep_login_settings::switch::Files;
use eggkeep_login_settings::wallpaper::Store;
use zbus::connection::Builder;

/// The AppArmor profile the service must run under.
const PROFILE: &str = "eggkeep-login-settings";

/// The folder of the wallpaper, which systemd makes for the service (`StateDirectory=`).
const FOLDER: &str = "/var/lib/eggkeep-login-screen";

/// How long the service waits for another call.
const IDLE_LIMIT: Duration = Duration::from_secs(60);

/// Refuses to run unconfined, then serves until nobody has called for [`IDLE_LIMIT`].
fn main() -> ExitCode {
    match own_label() {
        Some(label) if enforced(&label, PROFILE) => {}
        label => {
            eprintln!(
                "eggkeep-login-settings: refusing to run: the AppArmor profile {PROFILE} does not enforce this process (label: {})",
                label.as_deref().map_or("none", str::trim)
            );
            return ExitCode::FAILURE;
        }
    }
    let activity = Activity::default();
    let result = futures_lite::future::block_on(async {
        let _connection = serve(
            Builder::system(),
            Store::new(FOLDER),
            Files::default(),
            activity.clone(),
        )
        .await?;
        while !activity.idle_for(IDLE_LIMIT) {
            async_io::Timer::after(Duration::from_secs(5)).await;
        }
        Ok::<(), zbus::Error>(())
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("eggkeep-login-settings: cannot serve {BUS_NAME}: {e}");
            ExitCode::FAILURE
        }
    }
}
