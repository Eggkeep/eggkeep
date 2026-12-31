//! The service on a private bus, with a stand-in for polkit and one for systemd: who is asked, and what changes only
//! after a yes. The real polkit, systemd and AppArmor are tried in the virtual machine.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::symlink;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use eggkeep_login_settings::api::{serve, Activity, BUS_NAME, CHANGE_ACTION, OBJECT_PATH};
use eggkeep_login_settings::switch::{Files, OFF_UNIT, ON_UNIT};
use eggkeep_login_settings::wallpaper::Store;
use futures_lite::future::block_on;
use zbus::connection::Builder;
use zbus::{interface, Connection};
use zbus::{Fd, OwnedObjectPath, OwnedVariant};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n and more";

/// A private bus that lives as long as this value.
struct Daemon(Child, String);

impl Daemon {
    fn start() -> Self {
        let mut child = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon must be installed");
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        Self(child, address.trim().to_string())
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

type Log = Arc<Mutex<Vec<String>>>;

/// polkit, which answers every question the same: "yes", "no" or "dismissed".
struct Authority(&'static str, Log);

#[interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl Authority {
    fn check_authorization(
        &self,
        subject: (String, HashMap<String, OwnedVariant>),
        action: String,
        _details: HashMap<String, String>,
        flags: u32,
        _cancel: String,
    ) -> (bool, bool, HashMap<String, String>) {
        let name = String::try_from(subject.1["name"].clone()).unwrap();
        self.1
            .lock()
            .unwrap()
            .push(format!("polkit {} {name} {action} {flags}", subject.0));
        let mut details = HashMap::new();
        if self.0 == "dismissed" {
            details.insert("polkit.dismissed".to_string(), "true".to_string());
        }
        (self.0 == "yes", false, details)
    }
}

/// systemd, whose units change the files as `eggkeep-greetd` does.
struct Systemd(Files, Log);

#[interface(name = "org.freedesktop.systemd1.Manager")]
impl Systemd {
    fn start_unit(&self, unit: String, mode: String) -> OwnedObjectPath {
        self.1
            .lock()
            .unwrap()
            .push(format!("systemd {unit} {mode}"));
        show(&self.0, unit == ON_UNIT);
        OwnedObjectPath::try_from("/job/1").unwrap()
    }
}

fn show(files: &Files, eggkeep: bool) {
    let unit = if eggkeep { "greetd" } else { "sddm" };
    let _ = std::fs::remove_file(&files.display_manager);
    symlink(
        format!("/usr/lib/systemd/system/{unit}.service"),
        &files.display_manager,
    )
    .unwrap();
    let was = if eggkeep { "# eggkeep, was: x\n" } else { "" };
    std::fs::write(&files.greetd, was).unwrap();
}

struct World {
    page: Connection,
    log: Log,
    store: Store,
    _others: Vec<Connection>,
    _dir: tempfile::TempDir,
    _daemon: Daemon,
}

fn world(polkit: Option<&'static str>) -> World {
    let daemon = Daemon::start();
    let dir = tempfile::TempDir::new().unwrap();
    let files = Files {
        display_manager: dir.path().join("dm"),
        greetd: dir.path().join("greetd"),
    };
    show(&files, false);
    let log = Log::default();
    let store = Store::new(dir.path());
    let bus = || Builder::address(daemon.1.as_str());
    let (page, others) = block_on(async {
        let mut others = vec![
            bus()
                .name("org.freedesktop.systemd1")
                .serve_at(
                    "/org/freedesktop/systemd1",
                    Systemd(files.clone(), log.clone()),
                )
                .build()
                .await
                .unwrap(),
            serve(bus(), store.clone(), files, Activity::default())
                .await
                .unwrap(),
        ];
        if let Some(says) = polkit {
            others.push(
                bus()
                    .name("org.freedesktop.PolicyKit1")
                    .serve_at(
                        "/org/freedesktop/PolicyKit1/Authority",
                        Authority(says, log.clone()),
                    )
                    .build()
                    .await
                    .unwrap(),
            );
        }
        (bus().build().await.unwrap(), others)
    });
    World {
        page,
        log,
        store,
        _others: others,
        _dir: dir,
        _daemon: daemon,
    }
}

impl World {
    /// Calls `member` and returns "" or the last part of the error's name.
    fn call<B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType>(
        &self,
        member: &str,
        body: &B,
    ) -> String {
        let reply = block_on(self.page.call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(BUS_NAME),
            member,
            body,
        ));
        match reply {
            Ok(_) => String::new(),
            Err(zbus::Error::MethodError(name, ..)) => name.rsplit('.').next().unwrap().to_string(),
            Err(e) => panic!("{e}"),
        }
    }
    fn state(&self) -> (bool, bool) {
        block_on(self.page.call_method(
            Some(BUS_NAME),
            OBJECT_PATH,
            Some(BUS_NAME),
            "GetState",
            &(),
        ))
        .unwrap()
        .body()
        .deserialize()
        .unwrap()
    }
    fn picture(&self, bytes: &[u8]) -> String {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(bytes).unwrap();
        self.call("SetWallpaper", &(Fd::from(&file),))
    }
}

#[test]
fn after_a_yes_the_login_screen_goes_on_and_off_with_the_two_units() {
    let w = world(Some("yes"));
    assert_eq!(w.state(), (false, false));
    assert_eq!(w.call("SetEnabled", &(true,)), "");
    assert_eq!(w.state(), (true, false));
    assert_eq!(w.call("SetEnabled", &(false,)), "");
    assert_eq!(w.state(), (false, false));
    let me = w.page.unique_name().unwrap().to_string();
    let asked = format!("polkit system-bus-name {me} {CHANGE_ACTION} 1");
    let expected = [
        asked.clone(),
        format!("systemd {ON_UNIT} replace"),
        asked,
        format!("systemd {OFF_UNIT} replace"),
    ];
    assert_eq!(*w.log.lock().unwrap(), expected);
}

#[test]
fn a_wallpaper_arrives_as_an_open_file() {
    let w = world(Some("yes"));
    assert_eq!(w.picture(PNG), "");
    assert_eq!(w.state(), (false, true));
    assert_eq!(std::fs::read(w.store.path()).unwrap(), PNG);
    assert_eq!(w.picture(b"#!/bin/sh"), "NotAPicture");
    assert_eq!(w.state(), (false, true));
    assert_eq!(w.call("RemoveWallpaper", &()), "");
    assert_eq!(w.state(), (false, false));
}

#[test]
fn without_a_yes_of_polkit_nothing_changes() {
    for (says, error) in [
        (Some("no"), "NotAuthorised"),
        (Some("dismissed"), "Dismissed"),
        (None, "Unavailable"),
    ] {
        let w = world(says);
        std::fs::write(w.store.path(), PNG).unwrap();
        assert_eq!(w.call("SetEnabled", &(true,)), error);
        assert_eq!(w.picture(b"\xff\xd8\xff another"), error);
        assert_eq!(w.call("RemoveWallpaper", &()), error);
        assert_eq!(w.state(), (false, true), "{error}");
        assert_eq!(std::fs::read(w.store.path()).unwrap(), PNG);
        assert!(!w
            .log
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with("systemd")));
    }
}

#[test]
fn saying_what_is_set_asks_nobody() {
    let w = world(Some("no"));
    assert_eq!(w.state(), (false, false));
    assert!(w.log.lock().unwrap().is_empty());
}
