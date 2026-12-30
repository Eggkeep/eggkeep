//! Shows another page of Linux Hello in System Settings.
//!
//! The overview says what needs attention, and a button there leads to the page where the person can do something about
//! it. System Settings runs already, because the overview is one of its pages, so this is one call on the person's own
//! bus to the program that shows the page. That call is what `systemsettings NAME` sends when the program is open; it
//! starts nothing and reads back only whether it worked (ADR-0026, amendment of 2026-11-22;
//! `a_page_opens_in_the_running_system_settings`).
//!
//! The pages are a closed list, so no text from outside becomes an argument (`only_a_page_of_linux_hello_can_be_opened`).
//!
//! C4 component: `agentLink` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

use std::collections::HashMap;
use std::time::Duration;

use zbus::{Connection, Variant};

/// The pages of Linux Hello, by the names of their descriptions in `plasma/kcm/`.
const PAGES: &[&str] = &[
    "kcm_linuxhello",
    "kcm_linuxhello_pin",
    "kcm_linuxhello_fingerprint",
    "kcm_linuxhello_face",
    "kcm_linuxhello_passkeys",
    "kcm_linuxhello_methods",
];

/// The bus name of System Settings.
const SYSTEM_SETTINGS: &str = "org.kde.systemsettings";

/// How long to wait for System Settings.
const PAGE_WAIT: Duration = Duration::from_secs(5);

/// Whether the running System Settings took the request to show `page`. `false` when it does not run, as in
/// `kcmshell6`, and for a name that is not on the list.
pub(crate) async fn opens(connection: zbus::Result<Connection>, page: &str) -> bool {
    if !PAGES.contains(&page) {
        return false;
    }
    let asked = async {
        let status: i32 = connection?
            .call_method(
                Some(SYSTEM_SETTINGS),
                "/org/kde/systemsettings",
                Some("org.kde.KDBusService"),
                "CommandLine",
                &(
                    ["systemsettings", page].as_slice(),
                    "/",
                    HashMap::<&str, Variant<'_>>::new(),
                ),
            )
            .await?
            .body()
            .deserialize()?;
        Ok(status == 0)
    };
    let limit = async {
        async_io::Timer::after(PAGE_WAIT).await;
        Err(zbus::Error::Failure(
            "System Settings gave no answer".into(),
        ))
    };
    futures_lite::future::or(asked, limit)
        .await
        .unwrap_or(false)
}

#[cfg(test)]
mod tests;
