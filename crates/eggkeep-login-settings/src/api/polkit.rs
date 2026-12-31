//! Asks polkit, the service that decides whether a program may do something for a person, and that asks the person for
//! an administrator's password when the rules say so. This service never sees that password.
//!
//! The subject is the caller's bus connection, which a process cannot fake by using a process id again. polkit answers
//! this service's account about another program because the action's file names it as an owner.

use std::collections::HashMap;
use std::time::Duration;

use futures_lite::future;
use zbus::{Connection, Proxy, Variant};

/// The flag that lets polkit ask the person (`AllowUserInteraction`).
const ALLOW_USER_INTERACTION: u32 = 1;

/// How long the person may take to answer.
const ANSWER_LIMIT: Duration = Duration::from_secs(120);

/// What polkit answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The caller may do it.
    Yes,
    /// A wrong password, or the rules say no.
    No,
    /// The person closed the window.
    Dismissed,
    /// polkit is not there, did not answer in time, or answered in another shape.
    Unavailable,
}

/// Asks over `connection` whether the connection `sender` (such as `:1.42`) may do `action`.
pub async fn check(connection: &Connection, sender: &str, action: &str) -> Answer {
    let answer = future::or(ask(connection, sender, action), async {
        async_io::Timer::after(ANSWER_LIMIT).await;
        None
    })
    .await;
    answer.unwrap_or(Answer::Unavailable)
}

/// The call itself; `None` when it could not be made.
async fn ask(connection: &Connection, sender: &str, action: &str) -> Option<Answer> {
    let authority = Proxy::new(
        connection,
        "org.freedesktop.PolicyKit1",
        "/org/freedesktop/PolicyKit1/Authority",
        "org.freedesktop.PolicyKit1.Authority",
    )
    .await
    .ok()?;
    let mut details: HashMap<&str, Variant<'_>> = HashMap::new();
    details.insert("name", Variant::from(sender));
    let none: HashMap<&str, &str> = HashMap::new();
    let (authorised, _challenge, details): (bool, bool, HashMap<String, String>) = authority
        .call(
            "CheckAuthorization",
            &(
                ("system-bus-name", details),
                action,
                none,
                ALLOW_USER_INTERACTION,
                "",
            ),
        )
        .await
        .ok()?;
    Some(if authorised {
        Answer::Yes
    } else if details.get("polkit.dismissed").map(String::as_str) == Some("true") {
        Answer::Dismissed
    } else {
        Answer::No
    })
}
