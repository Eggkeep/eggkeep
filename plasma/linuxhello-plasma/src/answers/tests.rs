//! Tests of the links to the website against a stand-in for the desktop's portal on a private bus.

use std::sync::{Arc, Mutex};

use futures_lite::future::block_on;

use super::*;
use crate::testbus::Daemon;

/// The calls the portal got: the parent window, the address and how many options.
type Calls = Arc<Mutex<Vec<(String, String, usize)>>>;

/// A portal that gives every request the same answer.
struct FakePortal {
    calls: Calls,
    answer: u32,
}

#[zbus::interface(name = "org.freedesktop.portal.OpenURI")]
impl FakePortal {
    #[zbus(name = "OpenURI")]
    async fn open_uri(
        &self,
        parent: String,
        address: String,
        options: HashMap<String, OwnedVariant>,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> OwnedObjectPath {
        self.calls
            .lock()
            .unwrap()
            .push((parent, address, options.len()));
        let caller = header.sender().unwrap().to_string();
        let path = "/org/freedesktop/portal/desktop/request/1/a";
        // Somebody else's request first: its answer says nothing about this one.
        for (path, code) in [
            ("/org/freedesktop/portal/desktop/request/1/b", 9),
            (path, self.answer),
        ] {
            let body = (code, HashMap::<&str, Variant<'_>>::new());
            connection
                .emit_signal(
                    Some(caller.as_str()),
                    path,
                    "org.freedesktop.portal.Request",
                    "Response",
                    &body,
                )
                .await
                .unwrap();
        }
        OwnedObjectPath::try_from(path).unwrap()
    }
}

/// Opens `address` with a portal that answers `answer`: whether it must be shown, and the portal's calls.
fn opened(address: &str, answer: u32) -> (bool, Vec<(String, String, usize)>) {
    let daemon = Daemon::start();
    let calls = Calls::default();
    let shown = block_on(async {
        let portal = FakePortal {
            calls: calls.clone(),
            answer,
        };
        let _portal = zbus::connection::Builder::address(daemon.address.as_str())
            .name(PORTAL)
            .serve_at("/org/freedesktop/portal/desktop", portal)
            .build()
            .await
            .unwrap();
        must_be_shown(connect(&daemon).await, address).await
    });
    let calls = calls.lock().unwrap().clone();
    (shown, calls)
}

/// A page's connection to the private bus.
async fn connect(daemon: &Daemon) -> zbus::Result<Connection> {
    zbus::connection::Builder::address(daemon.address.as_str())
        .build()
        .await
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn an_answer_opens_through_the_desktops_portal() {
    let address = address("forgot-pin").unwrap();
    let (shown, calls) = opened(&address, 0);
    assert!(!shown);
    let expected = "https://linuxhello.github.io/questions.html#forgot-pin";
    assert_eq!(calls, [(String::new(), expected.to_string(), 0)]);
}

#[test]
fn a_name_that_is_not_on_the_list_opens_nothing() {
    for name in [
        "",
        "forgot",
        "forgot-pin ",
        "forgot-pin&x",
        "https://example.org",
        "../x",
    ] {
        assert_eq!(address(name), None, "{name:?}");
    }
}

#[test]
#[ignore = "needs dbus-daemon; run with `cargo test -- --ignored`"]
fn an_answer_the_desktop_cannot_open_is_shown_as_an_address() {
    let address = address("why-pin").unwrap();
    assert!(opened(&address, 2).0, "the portal failed");
    assert!(
        !opened(&address, CLOSED_BY_THE_PERSON).0,
        "the person closed the question"
    );
    let daemon = Daemon::start();
    let without_portal = block_on(async { must_be_shown(connect(&daemon).await, &address).await });
    assert!(without_portal, "no portal on the bus");
    let without_bus = block_on(must_be_shown(
        Err(zbus::Error::Failure("no bus".into())),
        &address,
    ));
    assert!(without_bus);
}
