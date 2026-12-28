//! Opens an answer of the project's page of questions and answers in the person's browser (#833).
//!
//! Some things in Linux Hello puzzle people, such as a PIN that is locked or a passkey that is on this
//! computer only. The settings pages and the setup wizard put a link beside them. QML names the
//! answer; the addresses are here alone, as a closed list, so no text from outside ever becomes an
//! address (`a_name_that_is_not_on_the_list_opens_nothing`).
//!
//! The desktop opens the page: one call to the desktop portal (`OpenURI`) on the person's own bus, as
//! ADR-0026 allows. This part starts no program and reads nothing back but whether it worked
//! (`an_answer_opens_through_the_desktops_portal`). When it did not, the page shows the address
//! (`an_answer_the_desktop_cannot_open_is_shown_as_an_address`).
//!
//! `scripts/check-website-answers.sh` checks that the published page has an anchor for every name.
//!
//! C4 component: `agentLink` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

use std::collections::HashMap;
use std::time::Duration;

use futures_lite::StreamExt;
use zbus::{Connection, MatchRule, MessageStream};
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

/// The page of questions and answers.
const PAGE: &str = "https://linuxhello.github.io/questions.html";

/// The answers a window may open, each by the name of its anchor on [`PAGE`].
const ANSWERS: &[&str] = &[
    "chrome-two-windows",
    "forgot-pin",
    "no-face",
    "other-computers",
    "pin-locked",
    "pin-paused",
    "sudo-face",
    "why-pin",
];

/// The portal's bus name.
const PORTAL: &str = "org.freedesktop.portal.Desktop";

/// How long to wait for the portal. The desktop may ask the person first which browser to use.
const ANSWER_WAIT: Duration = Duration::from_secs(120);

/// The portal's word for a request that the person closed.
const CLOSED_BY_THE_PERSON: u32 = 1;

/// The address of the answer `name`, or `None` when it is not on the list.
pub(crate) fn address(name: &str) -> Option<String> {
    ANSWERS.contains(&name).then(|| format!("{PAGE}#{name}"))
}

/// Asks the desktop to open `address`. Whether the person needs to see the address instead: `false`
/// when it is open or the person closed the desktop's own question.
pub(crate) async fn must_be_shown(connection: zbus::Result<Connection>, address: &str) -> bool {
    let asked = async { open(&connection?, address).await };
    let limit = async {
        async_io::Timer::after(ANSWER_WAIT).await;
        Err(zbus::Error::Failure("the portal gave no answer".into()))
    };
    !matches!(
        futures_lite::future::or(asked, limit).await,
        Ok(0 | CLOSED_BY_THE_PERSON)
    )
}

/// Asks the portal to open `address` and returns its answer: 0 for done, 1 for closed by the person, else
/// failed. The connection must stay until then: the portal drops the request of a program that left.
///
/// # Errors
///
/// When there is no portal or it refuses the call.
async fn open(connection: &Connection, address: &str) -> zbus::Result<u32> {
    // Listening starts before the call, so that a fast answer is not missed.
    let answers = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(PORTAL)
        .interface("org.freedesktop.portal.Request")
        .member("Response")
        .build()?;
    let mut answers = MessageStream::for_match_rule(answers, connection, None).await?;
    let request: OwnedObjectPath = connection
        .call_method(
            Some(PORTAL),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.OpenURI"),
            "OpenURI",
            &("", address, HashMap::<&str, Variant<'_>>::new()),
        )
        .await?
        .body()
        .deserialize()?;
    while let Some(answer) = answers.next().await {
        let answer = answer?;
        if answer.header().path().map(|p| p.as_str()) == Some(request.as_str()) {
            let (code, _): (u32, HashMap<String, OwnedVariant>) = answer.body().deserialize()?;
            return Ok(code);
        }
    }
    Err(zbus::Error::Failure("the bus closed".into()))
}

#[cfg(test)]
mod tests;
