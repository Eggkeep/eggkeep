//! A round of changes to a person's fingers and face after one PIN (ADR-0027, amendment of 2026-12-28;
//! #827): `OpenEnrolment` on a prompt with the PIN on the PIN socket, then each change on the same prompt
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
use zeroize::Zeroizing;

use super::{act, call, open_flow, unless_stopped};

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
    /// A touch of a finger recording: the step, how many are done and needed.
    Step(String, u32, u32),
    /// This change ended, with `Ok` or with why not.
    Ended(Change, Result<(), String>),
    /// The next change needs the PIN again.
    Closed,
}

/// Opens a round with `pin`, makes the change `first`, if there is one, and then every change that `orders`
/// brings. Ends when
/// the page drops its sender, when `quiet` passes without a change, when the person cancels one with `stop`,
/// and when the Agent closed the round. A wrong PIN is told as the end of `first`, or as [`Told::Closed`] without one, and
/// no round opens.
#[allow(clippy::too_many_arguments)] // one round, told apart from what the page and a test give it
pub(crate) async fn hold(
    connection: &Connection,
    socket: &Path,
    uid: u32,
    pin: Zeroizing<Vec<u8>>,
    first: Option<Change>,
    orders: &mpsc::Receiver<Change>,
    stop: &AtomicBool,
    quiet: Duration,
    tell: &mut (dyn FnMut(Told) + Send),
) {
    let open = ("OpenEnrolment", None);
    let pins = [pin];
    let opening = async {
        let nothing = &mut |_: &str, _, _| {};
        Ok(open_flow(connection, socket, uid, "round", open, &pins, nothing).await)
    };
    let (prompt, outcome) = match until_stopped(stop, opening).await {
        Ok(opened) => opened,
        Err(why) => return tell(refused(first, why)),
    };
    drop(pins);
    if let Err(why) = outcome {
        let _ = call(connection, "ClosePrompt", &(prompt.as_str(),)).await;
        return tell(refused(first, why));
    }
    tell(Told::Open);
    let mut waiting = first;
    loop {
        let next = match waiting.take() {
            Some(change) => change,
            None => match orders.recv_timeout(quiet) {
                Ok(change) => change,
                Err(_) => {
                    tell(Told::Closed);
                    break;
                }
            },
        };
        let ended = {
            let mut step = |step: &str, done, needed| tell(Told::Step(step.into(), done, needed));
            let change = act(
                connection,
                socket,
                prompt.as_str(),
                next.member(),
                &[],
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

/// What the page is told when no round opened, because of `why`.
pub(super) fn refused(first: Option<Change>, why: String) -> Told {
    first.map_or(Told::Closed, |change| Told::Ended(change, Err(why)))
}

/// [`unless_stopped`] for an action with a value.
async fn until_stopped<T>(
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
