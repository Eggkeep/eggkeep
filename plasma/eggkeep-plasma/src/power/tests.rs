use super::*;
use crate::testbus::Daemon;
use futures_lite::future::block_on;
use std::sync::{Arc, Mutex};
use zbus::connection::Builder;
use zbus::{fdo, interface};

type Log = Arc<Mutex<Vec<String>>>;

/// A stand-in for logind: answers `restart` and `shut_down` to the two questions, and refuses to do either when
/// `refuses`.
struct Logind {
    restart: &'static str,
    shut_down: &'static str,
    refuses: bool,
    log: Log,
}

impl Logind {
    fn asked(&self, what: String) -> fdo::Result<()> {
        self.log.lock().unwrap().push(what);
        if self.refuses {
            return Err(fdo::Error::AccessDenied("no".into()));
        }
        Ok(())
    }
}

#[interface(name = "org.freedesktop.login1.Manager")]
impl Logind {
    fn can_reboot(&self) -> &str {
        self.restart
    }
    fn can_power_off(&self) -> &str {
        self.shut_down
    }
    fn reboot(&self, interactive: bool) -> fdo::Result<()> {
        self.asked(format!("Reboot {interactive}"))
    }
    fn power_off(&self, interactive: bool) -> fdo::Result<()> {
        self.asked(format!("PowerOff {interactive}"))
    }
}

/// A bus with the stand-in, a connection of the login screen, and what was asked for.
fn world(
    restart: &'static str,
    shut_down: &'static str,
    refuses: bool,
) -> (Connection, Log, Daemon, Connection) {
    let daemon = Daemon::start();
    let log = Log::default();
    let logind = Logind {
        restart,
        shut_down,
        refuses,
        log: log.clone(),
    };
    let bus = || Builder::address(daemon.address.as_str());
    let (screen, other) = block_on(async {
        let service = bus().name(LOGIND).serve_at(OBJECT, logind);
        let other = service.build().await.unwrap();
        (bus().build().await.unwrap(), other)
    });
    (screen, log, daemon, other)
}

#[test]
fn only_yes_offers_a_restart_or_a_shutdown() {
    let offered = |restart, shut_down| {
        let (screen, log, _daemon, _other) = world(restart, shut_down, false);
        let offered = block_on(read(&screen));
        assert!(log.lock().unwrap().is_empty(), "asking must do nothing");
        (offered.restart, offered.shut_down)
    };
    assert_eq!(offered("yes", "yes"), (true, true));
    assert_eq!(offered("yes", "no"), (true, false));
    assert_eq!(offered("challenge", "yes"), (false, true));
    assert_eq!(offered("na", "a new word"), (false, false));
}

#[test]
fn without_logind_nothing_is_offered() {
    let daemon = Daemon::start();
    let screen = block_on(Builder::address(daemon.address.as_str()).build()).unwrap();
    assert_eq!(block_on(read(&screen)), Offered::default());
    assert!(!block_on(ask(&screen, Wish::Restart)));
}

#[test]
fn logind_is_asked_without_a_question_to_the_person() {
    let (screen, log, _daemon, _other) = world("yes", "yes", false);
    assert!(block_on(ask(&screen, Wish::Restart)));
    assert_eq!(*log.lock().unwrap(), ["Reboot false"]);
    assert!(block_on(ask(&screen, Wish::ShutDown)));
    assert_eq!(*log.lock().unwrap(), ["Reboot false", "PowerOff false"]);
}

#[test]
fn a_refusal_is_told() {
    let (screen, _log, _daemon, _other) = world("yes", "yes", true);
    assert!(!block_on(ask(&screen, Wish::Restart)));
    assert!(!block_on(ask(&screen, Wish::ShutDown)));
}
