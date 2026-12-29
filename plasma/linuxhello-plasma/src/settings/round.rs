//! A round of changes to a person's fingers and face after one PIN (ADR-0027, amendment of 2026-12-28;
//! #827): `OpenEnrolment` on a prompt, the PIN in the Agent's window (#879), then each change on the same prompt
//! with no PIN, until the person presses Done, leaves the page, or [`QUIET`] passes without a change.
//!
//! The Agent decides whether the round is open; the page only stops counting on it a little earlier. When
//! the Agent closed it first, for example at a lock of the screen, it refuses the next change at once, and
//! the page asks for the PIN again (`a_round_that_the_agent_closed_asks_for_the_pin_again`).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use zbus::Connection;

use super::{act, call, open_flow, unless_stopped, Pins};

/// How long the page keeps a round without a change: a little less than the Agent's minute.
pub(crate) const QUIET: Duration = Duration::from_secs(55);

/// What `fingerResult` or `faceResult` says when a change came too late for its round.
pub(crate) const CLOSED: &str = "round-closed";

/// A change that a round may hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// Record this finger.
    RecordFinger(String),
    /// Delete this finger.
    DeleteFinger(String),
    /// Record a picture of the face.
    RecordFace,
    /// Delete the face.
    DeleteFace,
}

impl Change {
    /// The Agent's member for it, with its argument after the prompt.
    fn member(&self) -> (&str, Option<&str>) {
        match self {
            Self::RecordFinger(finger) => ("EnrolFingerprint", Some(finger)),
            Self::DeleteFinger(finger) => ("DeleteFingerprint", Some(finger)),
            Self::RecordFace => ("EnrolFace", None),
            Self::DeleteFace => ("DeleteFace", None),
        }
    }

    /// Whether it is about a finger, so that its words go to `fingerResult` and not to `faceResult`.
    pub(crate) fn is_finger(&self) -> bool {
        matches!(self, Self::RecordFinger(_) | Self::DeleteFinger(_))
    }

    /// The words of the result property while it runs and when it is done.
    pub(crate) fn words(&self) -> (&'static str, &'static str) {
        match self {
            Self::RecordFinger(_) | Self::RecordFace => ("recording", "recorded"),
            Self::DeleteFinger(_) | Self::DeleteFace => ("deleting", "deleted"),
        }
    }
}

/// What the page hears from its round.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Told {
    /// The PIN was right: changes need none now.
    Open,
    /// No round opened, and why.
    NotOpened(String),
    /// A touch of a finger recording: the step, how many are done and needed.
    Step(String, u32, u32),
    /// This change ended, with `Ok` or with why not.
    Ended(Change, Result<(), String>),
    /// The next change needs the PIN again.
    Closed,
}

/// Opens a round, for which the Agent's window asks for the PIN, and then makes every change that `orders` brings.
/// Ends when the page drops its sender, when `quiet` passes without a change, when the person cancels one with
/// `stop`, and when the Agent closed the round. When none opens, that is told as [`Told::NotOpened`] and nothing
/// changes.
pub(crate) async fn hold(
    connection: &Connection,
    uid: u32,
    orders: &mpsc::Receiver<Change>,
    stop: &AtomicBool,
    quiet: Duration,
    tell: &mut (dyn FnMut(Told) + Send),
) {
    let open = ("OpenEnrolment", None);
    // No PIN goes over the PIN socket from here.
    let socket = Path::new("");
    let opening = async {
        let nothing = &mut |_: &str, _, _| {};
        Ok(open_flow(
            connection,
            socket,
            uid,
            "round",
            open,
            Pins::Window,
            nothing,
        )
        .await)
    };
    let (prompt, outcome) = match until_stopped(stop, opening).await {
        Ok(opened) => opened,
        Err(why) => return tell(Told::NotOpened(why)),
    };
    if let Err(why) = outcome {
        let _ = call(connection, "ClosePrompt", &(prompt.as_str(),)).await;
        return tell(Told::NotOpened(why));
    }
    tell(Told::Open);
    loop {
        let Ok(next) = orders.recv_timeout(quiet) else {
            tell(Told::Closed);
            break;
        };
        let ended = {
            let mut step = |step: &str, done, needed| tell(Told::Step(step.into(), done, needed));
            let change = act(
                connection,
                socket,
                prompt.as_str(),
                next.member(),
                Pins::None,
                &mut step,
            );
            unless_stopped(stop, change).await
        };
        let late = ended.as_ref().is_err_and(|why| why == "Denied");
        let over = late || stop.load(Ordering::Relaxed);
        // Said first, so that the page asks for the PIN as soon as it shows how the change ended.
        if over {
            tell(Told::Closed);
        }
        let ended = if late { Err(CLOSED.to_string()) } else { ended };
        tell(Told::Ended(next, ended));
        if over {
            break;
        }
    }
    let _ = call(connection, "ClosePrompt", &(prompt.as_str(),)).await;
}

/// [`unless_stopped`] for an action with a value.
pub(super) async fn until_stopped<T>(
    stop: &AtomicBool,
    action: impl core::future::Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let mut value = None;
    unless_stopped(stop, async {
        value = Some(action.await?);
        Ok(())
    })
    .await?;
    value.ok_or_else(|| "Unavailable".to_string())
}
