//! Tests of the way to another page against a stand-in for System Settings on a private bus.

use std::sync::{Arc, Mutex};

use futures_lite::future::block_on;
use zbus::OwnedVariant;

use super::*;
use crate::testbus::Daemon;

/// The command lines that System Settings got.
type Calls = Arc<Mutex<Vec<Vec<String>>>>;

/// A System Settings that ends every request with the same status.
struct FakeSettings {
    calls: Calls,
    status: i32,
}

#[zbus::interface(name = "org.kde.KDBusService")]
impl FakeSettings {
    fn command_line(
        &self,
        arguments: Vec<String>,
        _folder: String,
        _platform: HashMap<String, OwnedVariant>,
    ) -> i32 {
        self.calls.lock().unwrap().push(arguments);
        self.status
    }
}

/// Asks for `page` while a System Settings runs that answers `status`: whether it opened, and what was asked.
fn asked(page: &str, status: i32) -> (bool, Vec<Vec<String>>) {
    let daemon = Daemon::start();
    let calls = Calls::default();
    let opened = block_on(async {
        let settings = FakeSettings {
            calls: calls.clone(),
            status,
        };
        let _settings = zbus::connection::Builder::address(daemon.address.as_str())
            .name(SYSTEM_SETTINGS)
            .serve_at("/org/kde/systemsettings", settings)
            .build()
            .await
            .unwrap();
        opens(connect(&daemon).await, page).await
    });
    let calls = calls.lock().unwrap().clone();
    (opened, calls)
}

/// A page's connection to the private bus.
async fn connect(daemon: &Daemon) -> zbus::Result<Connection> {
    zbus::connection::Builder::address(daemon.address.as_str())
        .build()
        .await
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn a_page_opens_in_the_running_system_settings() {
    let (opened, calls) = asked("kcm_linuxhello_pin", 0);
    assert!(opened);
    assert_eq!(calls, [["systemsettings", "kcm_linuxhello_pin"]]);
    assert!(!asked("kcm_linuxhello_pin", 1).0, "it refused");
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn without_system_settings_the_page_hears_that_nothing_opened() {
    let daemon = Daemon::start();
    assert!(!block_on(async {
        opens(connect(&daemon).await, "kcm_linuxhello_pin").await
    }));
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn only_a_page_of_linux_hello_can_be_opened() {
    for name in ["", "kcm_users", "kcm_linuxhello_", "--help", "../x"] {
        assert_eq!(asked(name, 0), (false, Vec::new()), "{name:?}");
    }
}

/// A page that is added or renamed must be on the list too.
#[test]
fn the_list_has_every_page() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../kcm");
    let mut found: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .filter_map(|entry| entry.unwrap().file_name().into_string().ok())
        .filter_map(|name| name.strip_suffix(".json").map(str::to_string))
        .collect();
    found.sort();
    let mut listed = PAGES.to_vec();
    listed.sort_unstable();
    assert_eq!(found, listed);
}
