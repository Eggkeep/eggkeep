//! The Rust behind the `AgentSettings` QML object, through which Linux Hello's page in System
//! Settings reads and changes the caller's own settings (#322, ADR-0027).
//!
//! `refresh()` reads the conditions (`GetStatus`), the PIN's state (`GetPinState`), the PIN rules
//! (`GetPinRules`), the policy in force with what the administrator manages (`GetEffectivePolicy`)
//! and the user's own layer (`GetUserPolicy`), and hands each to QML as JSON. `setUserPolicyText(text)`
//! writes the user's layer: `SetUserPolicy` on a prompt, for which the Agent wants the PIN (ADR-0018,
//! amendment of 2026-12-06; `saving_the_policy_sends_the_toml_unchanged_and_asks_in_the_window`). The Agent
//! refuses what the administrator forbids, the page only shows it; how the save ended is
//! `policyResult`. `setPin(new)` and `changePin(current, new)` run a PIN change as
//! `linuxhello-ctl pin` does: `OpenPrompt`, `Subscribe`, `SetPin` or `ChangePin`, then for each PIN
//! `ExpectPin` and the PIN itself on the Agent's PIN socket, never on the bus (ADR-0021,
//! `a_pin_goes_only_over_the_pin_socket_and_never_on_the_bus`), then the prompt's `Result`.
//!
//! Except where a PIN is chosen or changed and for the passkey file, no PIN comes to this code: after the call that
//! needs one, `AskForPin` has the Agent open Linux Hello's own window, which asks (ADR-0034, amendment of 2026-12-29;
//! #879, `a_change_asks_in_the_window_and_sends_no_pin`).
//!
//! The face sheet (#323, ADR-0027 point 3) works the same way: `refresh()` also asks `HasFace`;
//! `enrolFace()` and `deleteFace()` make a change in a round ([`round`]), which `openRound()` opens with
//! `OpenEnrolment` and the PIN in the window. How that went is `roundResult`; while it is open, `roundOpen` is true.
//! `testFace()` runs `TestFace` on a prompt with no PIN. How each ended is `faceResult`.
//!
//! The fingers (#323): `refresh()` also asks `ListFingerprints`; `enrolFinger(finger)` and
//! `deleteFinger(finger)` work in the same round, and each `EnrolProgress` step is shown in
//! `fingerProgress` (`each_touch_of_a_finger_recording_reaches_the_page`); `testFinger()` runs
//! `TestFingerprint` with no PIN, and `finishRound()` ends the round. "I forgot my PIN" is `reset()`: `Reset` on a
//! prompt, which makes polkit ask the person for the account password (ADR-0003, ADR-0027 point 5);
//! no PIN is sent (`a_reset_and_the_end_of_a_pin_lock_send_no_pin`). So that the page can name what a reset takes away,
//! `refresh()` also asks `ListPasskeyWebsites` (ADR-0027, amendment of 2026-12-22); a list that
//! cannot be read is `null`, never empty (`a_website_list_that_cannot_be_read_is_null_never_empty`).
//!
//! The passkey file (#706), the KeePassXC file that holds the passkeys a person can copy to another
//! computer: `setPasskeyFile(pin, password)` runs `SetPasskeyFile` on a prompt and sends the PIN and
//! then the file's password on the PIN socket (ADR-0021, amendment of 2026-12-23;
//! `setting_up_the_passkey_file_sends_both_secrets_only_over_the_pin_socket`). How it ended is
//! `passkeyFileResult`. So that the page can ask for a new password twice, `refresh()` looks whether
//! the file is there; it never opens it.
//!
//! `openAnswer(name)` has the desktop open an answer of the project's website (#833); see `answers`.
//! `openPage(name)` has System Settings show another page of Linux Hello; see `pages`.
//!
//! Every call runs on a thread of its own and hands its answer to Qt's thread; the page never waits
//! on the bus. It starts no program (ADR-0026).
//!
//! C4 component: `agentLink` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

pub(crate) mod round;

use core::pin::Pin;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use futures_lite::StreamExt;
use linuxhello_dbus::{PromptId, AGENT_BUS_NAME, AGENT_INTERFACE, AGENT_OBJECT_PATH};
use serde_json::json;
use zbus::message::Type;
use zbus::{Connection, MatchRule, Message, MessageStream};
use zeroize::Zeroizing;

use crate::answers;
use crate::bridge::qobject::AgentSettings;
use crate::pages;
use crate::passkey::visible;
use round::{Change, Told};

/// The Agent's PIN socket (the same path as the Agent's and `linuxhello-ctl`'s).
pub(crate) const PIN_SOCKET: &str = "/run/linuxhello/pin.sock";

/// The reply byte of the PIN socket for an accepted PIN.
const REPLY_ACCEPTED: u8 = 0;

/// How long a PIN change may take before the page says the Agent gave no answer.
const OUTCOME_WAIT: Duration = Duration::from_secs(60);

/// How much longer when the person types the PIN in the Agent's window, which stays for two minutes at most.
const WINDOW_WAIT: Duration = Duration::from_secs(120);

/// The passkey file below the home directory (the same value as `FILE` in the KeePassXC bridge's
/// `server.rs`, the one program that opens it).
const PASSKEY_FILE: &str = ".local/share/linuxhello/passkeys.kdbx";

/// The prefix of the Agent's error names; the page sees the rest (`Denied`, `Unavailable`, …).
const ERROR_PREFIX: &str = "io.github.LinuxHello.Error.";

/// The Rust side of `AgentSettings`: what the page shows, as the last answers of the Agent.
#[derive(Default)]
pub struct AgentSettingsRust {
    /// The conditions, `[[code, severity, sentence], …]`, or `null` when they could not be read.
    pub(crate) status_json: QString,
    /// `{"set": bool, "changedAt": seconds}`, or `null`.
    pub(crate) pin_json: QString,
    /// `{"min", "max", "required": […], "disallowed": […]}`, or `null`.
    pub(crate) rules_json: QString,
    /// `{"toml": text, "managed": [paths]}` of the policy in force, or `null`.
    pub(crate) policy_json: QString,
    /// The user's own layer as TOML text.
    pub(crate) user_policy: QString,
    /// The name of the last error (`Denied`, `Unavailable`, `InvalidPolicy`, …), or empty.
    pub(crate) error: QString,
    /// The last PIN change: empty, `running`, `success`, or why it failed.
    pub(crate) pin_result: QString,
    /// `{"has": bool}`: whether the person has a face model; `null` when the Agent cannot say
    /// (no face helper, or Howdy not installed); the page then says what is missing.
    pub(crate) face_json: QString,
    /// The last face action: empty, `recording`, `testing`, `deleting`, then `recorded`,
    /// `recognised`, `deleted`, or why it failed (`failure: no-face`, `Unavailable`, …).
    pub(crate) face_result: QString,
    /// The enrolled fingers by `fprintd`'s names, `["right-index-finger", …]`; `null` when the
    /// Agent cannot say (no fingerprint reader or no `fprintd`); the page then says what is missing.
    pub(crate) fingers_json: QString,
    /// The websites for which the person has a passkey in the TPM, by name, `["bank.example", …]`;
    /// `null` when the Agent cannot say, which is not the same as none.
    pub(crate) websites_json: QString,
    /// The last finger action: empty, `recording`, `deleting`, `testing`, then `recorded`, `deleted`,
    /// `recognised`, or why it failed (`failure: duplicate`, `round-closed`, …).
    pub(crate) finger_result: QString,
    /// The last step of a finger recording, `{"step": "lift", "done": 2, "needed": 0}`, or empty.
    pub(crate) finger_progress: QString,
    /// The last reset: empty, `resetting`, `reset`, or why not (`cancelled: `, `failure: …`).
    pub(crate) reset_result: QString,
    /// How ending the PIN lock early is going or ended: empty, `unlocking`, `unlocked`, or why not (#792).
    pub(crate) lock_result: QString,
    /// The last save of the user's layer: empty, `saving`, `saved`, or why not
    /// (`failure: not-recognised` for a wrong PIN, `InvalidPolicy`, …).
    pub(crate) policy_result: QString,
    /// Whether the person has a passkey file, `{"exists": bool}`; `null` when the home directory is
    /// not known.
    pub(crate) passkey_file_json: QString,
    /// The last set-up of the passkey file: empty, `running`, `ready`, or why not (`failure:
    /// not-recognised` for a wrong PIN, `failure: ` for a password that does not open the file, …).
    pub(crate) passkey_file_result: QString,
    /// The person's passkeys in the TPM while their list is open, `[{"number", "website", "name",
    /// "displayName", "createdAt"}, …]`; empty while it is closed.
    pub(crate) passkeys_json: QString,
    /// The last action on that list: empty, `opening`, `open`, `deleting`, `deleted`, `closed`, or why not
    /// (`failure: not-recognised` for a wrong PIN, `Damaged`, …).
    pub(crate) passkeys_result: QString,
    /// The address of the answer on the website that the desktop could not open, for the person to type;
    /// else empty.
    pub(crate) answer_address: QString,
    /// The page that System Settings did not open when the person asked for it; else empty.
    pub(crate) page_not_opened: QString,
    /// Tells the thread that holds the open list what to do; `None` while there is none.
    pub(crate) passkeys: Option<mpsc::Sender<ListOrder>>,
    /// Which opening of the list the page shows: what an earlier one still says is not for it.
    pub(crate) passkeys_opening: u64,
    /// Whether a round of changes is open, so that the next one needs no PIN.
    pub(crate) round_open: bool,
    /// How opening a round goes: empty, `asking` while the Agent's window asks for the PIN, `open`, or why not
    /// (`cancelled: `, `locked-out: `, `LimitReached`, `failure: `, …).
    pub(crate) round_result: QString,
    /// Tells the thread that holds the round what to change; dropping it ends the round.
    pub(crate) round: Option<mpsc::Sender<Change>>,
    /// The Cancel flag of that round, which is [`Self::stop`] while a change of the round runs.
    pub(crate) round_stop: Arc<AtomicBool>,
    /// Which round the page shows: what an earlier one says about itself is not for it.
    pub(crate) round_number: u64,
    /// Set when the person presses Cancel; each action that starts brings one of its own, and a round has one.
    pub(crate) stop: Arc<AtomicBool>,
    /// The Cancel flag of the last action, besides a round, for which the Agent's window asks for the PIN.
    pub(crate) window_stop: Arc<AtomicBool>,
}

impl Drop for AgentSettingsRust {
    /// The person left the page: a question in the Agent's window is taken back, or it would stay for two minutes
    /// and stand in the way of the next one (`leaving_the_page_takes_its_question_back`). What a round was just
    /// recording ends too, because nobody sees any more what the sensor waits for.
    fn drop(&mut self) {
        self.round_stop.store(true, Ordering::Relaxed);
        self.window_stop.store(true, Ordering::Relaxed);
    }
}

/// What the page asks of its open list of passkeys. Dropping the sender closes it.
pub(crate) enum ListOrder {
    /// Delete the passkey with this number.
    Delete(u32),
}

/// How often the thread that holds the open list asks whether the Agent still has it open: a lock of the
/// screen closes it there, and the names must then leave the page.
const LIST_POLL: Duration = Duration::from_secs(3);

/// What `refresh` read, as JSON texts for QML, and the first error met.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    /// See [`AgentSettingsRust::status_json`].
    pub(crate) status: String,
    /// See [`AgentSettingsRust::pin_json`].
    pub(crate) pin: String,
    /// See [`AgentSettingsRust::rules_json`].
    pub(crate) rules: String,
    /// See [`AgentSettingsRust::policy_json`].
    pub(crate) policy: String,
    /// See [`AgentSettingsRust::user_policy`].
    pub(crate) user_policy: String,
    /// See [`AgentSettingsRust::face_json`]. A refusal here is not a page error: a machine without
    /// Howdy has no face sheet, and the rest of the page works.
    pub(crate) face: String,
    /// See [`AgentSettingsRust::fingers_json`]; a refusal here is not a page error either.
    pub(crate) fingers: String,
    /// See [`AgentSettingsRust::websites_json`]; a refusal here is not a page error either.
    pub(crate) websites: String,
    /// The name of the first error, or empty.
    pub(crate) error: String,
}

/// The error name of a failed call: the Agent's name without its prefix, `Unavailable` for a bus
/// that failed in any other way (`a_refused_call_is_shown_as_its_error_name`).
pub(crate) fn error_name(error: &zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(name, _, _) => name
            .as_str()
            .strip_prefix(ERROR_PREFIX)
            .unwrap_or("Unavailable")
            .to_string(),
        _ => "Unavailable".to_string(),
    }
}

/// Calls `member` of the Agent with `body`.
pub(crate) async fn call<B>(
    connection: &Connection,
    member: &str,
    body: &B,
) -> zbus::Result<Message>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    connection
        .call_method(
            Some(AGENT_BUS_NAME),
            AGENT_OBJECT_PATH,
            Some(AGENT_INTERFACE),
            member,
            body,
        )
        .await
}

/// Reads everything the page shows. Each value that could not be read is `null` (or empty text),
/// and the first error is named; one refusal does not hide the others.
pub(crate) async fn read_all(connection: &Connection) -> Snapshot {
    let mut snapshot = Snapshot::default();
    let note = |error: &zbus::Error, snapshot: &mut Snapshot| {
        if snapshot.error.is_empty() {
            snapshot.error = error_name(error);
        }
    };
    snapshot.status = match read::<Vec<(String, String, String)>>(connection, "GetStatus").await {
        Ok(list) => json!(list
            .into_iter()
            .map(|(code, severity, sentence)| vec![code, severity, sentence])
            .collect::<Vec<_>>())
        .to_string(),
        Err(e) => {
            note(&e, &mut snapshot);
            "null".to_string()
        }
    };
    snapshot.pin = match read::<(bool, u64)>(connection, "GetPinState").await {
        Ok((set, changed_at)) => json!({"set": set, "changedAt": changed_at}).to_string(),
        Err(e) => {
            note(&e, &mut snapshot);
            "null".to_string()
        }
    };
    snapshot.rules =
        match read::<(u32, u32, Vec<String>, Vec<String>)>(connection, "GetPinRules").await {
            Ok((min, max, required, disallowed)) => {
                json!({"min": min, "max": max, "required": required, "disallowed": disallowed})
                    .to_string()
            }
            Err(e) => {
                note(&e, &mut snapshot);
                "null".to_string()
            }
        };
    snapshot.policy = match read::<(String, Vec<String>)>(connection, "GetEffectivePolicy").await {
        Ok((toml, managed)) => json!({"toml": toml, "managed": managed}).to_string(),
        Err(e) => {
            note(&e, &mut snapshot);
            "null".to_string()
        }
    };
    snapshot.user_policy = match read::<String>(connection, "GetUserPolicy").await {
        Ok(text) => text,
        Err(e) => {
            note(&e, &mut snapshot);
            String::new()
        }
    };
    snapshot.face = match read::<bool>(connection, "HasFace").await {
        Ok(has) => json!({ "has": has }).to_string(),
        Err(_) => "null".to_string(),
    };
    snapshot.fingers = match read::<Vec<String>>(connection, "ListFingerprints").await {
        Ok(fingers) => json!(fingers).to_string(),
        Err(_) => "null".to_string(),
    };
    snapshot.websites = match read::<Vec<String>>(connection, "ListPasskeyWebsites").await {
        Ok(websites) => json!(websites).to_string(),
        Err(_) => "null".to_string(),
    };
    snapshot
}

/// Calls `member` with no argument and reads its answer as `T`.
async fn read<T>(connection: &Connection, member: &str) -> zbus::Result<T>
where
    T: for<'d> serde::Deserialize<'d> + zbus::zvariant::Type,
{
    let reply = call(connection, member, &()).await?;
    reply.body().deserialize::<T>()
}

/// Writes the user's own policy layer: `SetUserPolicy` on a prompt, and the PIN in the Agent's window
/// (ADR-0018, amendment of 2026-12-06). `text` goes to the Agent unchanged
/// (`saving_the_policy_sends_the_toml_unchanged_and_asks_in_the_window`). `Ok(())`
/// once the layer is stored; otherwise as for [`pin_flow`] (`InvalidPolicy` for a text the schema
/// refuses, `failure: not-recognised` for a wrong PIN).
///
/// # Errors
///
/// As described; never the PIN.
pub(crate) async fn write_policy_flow(
    connection: &Connection,
    socket: &Path,
    uid: u32,
    text: &str,
) -> Result<(), String> {
    prompt_flow(
        connection,
        socket,
        uid,
        "policy",
        ("SetUserPolicy", Some(text)),
        Pins::Window,
        &mut |_, _, _| {},
    )
    .await
}

/// Sends one PIN on the PIN socket: two bytes of length, the PIN, and the Agent's reply byte.
pub(crate) fn send_pin(socket: &Path, pin: &[u8]) -> Result<bool, String> {
    let length = u16::try_from(pin.len()).map_err(|_| "TooLong".to_string())?;
    let mut stream = UnixStream::connect(socket).map_err(|_| "Unavailable".to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|_| "Unavailable".to_string())?;
    let mut frame = Zeroizing::new(length.to_be_bytes().to_vec());
    frame.extend_from_slice(pin);
    stream
        .write_all(&frame)
        .and_then(|()| stream.shutdown(std::net::Shutdown::Write))
        .map_err(|_| "Unavailable".to_string())?;
    let mut reply = [1_u8; 1];
    stream
        .read_exact(&mut reply)
        .map_err(|_| "Unavailable".to_string())?;
    Ok(reply[0] == REPLY_ACCEPTED)
}

/// Sets (`current` is `None`) or changes the caller's PIN, as `linuxhello-ctl pin` does. Returns
/// `Ok(())` for the prompt's `success`; otherwise the Agent's error name, or the prompt's result and
/// reason (`failure: not-recognised` for a wrong current PIN, for example). The prompt is closed in
/// every case.
///
/// # Errors
///
/// As described; never a PIN or anything derived from one.
pub(crate) async fn pin_flow(
    connection: &Connection,
    socket: &Path,
    uid: u32,
    current: Option<Zeroizing<Vec<u8>>>,
    new: Zeroizing<Vec<u8>>,
) -> Result<(), String> {
    let member = if current.is_some() {
        "ChangePin"
    } else {
        "SetPin"
    };
    let pins: Vec<Zeroizing<Vec<u8>>> = current.into_iter().chain(std::iter::once(new)).collect();
    prompt_flow(
        connection,
        socket,
        uid,
        "pin",
        (member, None),
        Pins::Typed(&pins),
        &mut |_, _, _| {},
    )
    .await
}

/// Sets up the caller's passkey file: `SetPasskeyFile` on a prompt, with the PIN and then the file's
/// `password` on the PIN socket. `Ok(())` for `success`; otherwise as for [`pin_flow`], and
/// `failure: ` without a reason when the PIN was right but the file was not set up.
///
/// # Errors
///
/// As described; never the PIN or the password.
pub(crate) async fn passkey_file_flow(
    connection: &Connection,
    socket: &Path,
    uid: u32,
    pin: Zeroizing<Vec<u8>>,
    password: Zeroizing<Vec<u8>>,
) -> Result<(), String> {
    prompt_flow(
        connection,
        socket,
        uid,
        "passkey-file",
        ("SetPasskeyFile", None),
        Pins::Typed(&[pin, password]),
        &mut |_, _, _| {},
    )
    .await
}

/// What `passkeyFileJson` says about the passkey file below `home`: whether something is there, and
/// nothing else (`the_page_is_told_only_whether_there_is_a_passkey_file`).
pub(crate) fn passkey_file_json(home: Option<&std::ffi::OsStr>) -> String {
    match home.map(Path::new).filter(|home| home.is_absolute()) {
        Some(home) => json!({ "exists": home.join(PASSKEY_FILE).exists() }).to_string(),
        None => "null".to_string(),
    }
}

/// Tests the caller's face once: `TestFace` on a prompt, with no PIN. `Ok(())` when the face was
/// recognised; otherwise as for [`pin_flow`] (`failure: not-recognised`, `failure: too-dark`).
///
/// # Errors
///
/// As described.
pub(crate) async fn test_face_flow(
    connection: &Connection,
    socket: &Path,
    uid: u32,
) -> Result<(), String> {
    prompt_flow(
        connection,
        socket,
        uid,
        "face",
        ("TestFace", None),
        Pins::None,
        &mut |_, _, _| {},
    )
    .await
}

/// Tests the caller's fingers once: `TestFingerprint` on a prompt, with no PIN. `Ok(())` when one of them was
/// recognised; otherwise as for [`pin_flow`] (`failure: not-recognised`, `failure: timeout`).
///
/// # Errors
///
/// As described.
pub(crate) async fn test_finger_flow(
    connection: &Connection,
    socket: &Path,
    uid: u32,
) -> Result<(), String> {
    prompt_flow(
        connection,
        socket,
        uid,
        "finger",
        ("TestFingerprint", None),
        Pins::None,
        &mut |_, _, _| {},
    )
    .await
}

/// The reset after a forgotten PIN (ADR-0003, ADR-0027 point 5): `Reset` on a prompt; polkit asks
/// the person for the account password in its own dialog, and the page sends no PIN. `Ok(())` when
/// the PIN and the keys it opened are gone, so that a new PIN can be set.
///
/// # Errors
///
/// As for [`pin_flow`]: `cancelled: ` when the person closed polkit's dialog, `failure:
/// not-recognised` when polkit said no.
pub(crate) async fn reset_flow(
    connection: &Connection,
    socket: &Path,
    uid: u32,
) -> Result<(), String> {
    prompt_flow(
        connection,
        socket,
        uid,
        "reset",
        ("Reset", None),
        Pins::None,
        &mut |_, _, _| {},
    )
    .await
}

/// Ends the caller's PIN lock before its time: `EndPinLock` on a prompt; polkit asks the person for the account password
/// in its own dialog, and the page sends no PIN (ADR-0027, amendment of 2026-12-27, second part).
///
/// # Errors
///
/// As for [`reset_flow`]; besides, `InvalidArgument` when the PIN is not locked any more and `LimitReached` when a lock
/// was ended early before and the right PIN was not used since.
pub(crate) async fn end_pin_lock_flow(
    connection: &Connection,
    socket: &Path,
    uid: u32,
) -> Result<(), String> {
    let member = ("EndPinLock", None);
    prompt_flow(
        connection,
        socket,
        uid,
        "lock",
        member,
        Pins::None,
        &mut |_, _, _| {},
    )
    .await
}

/// Opens the caller's list of passkeys: `OpenPasskeyList` on a prompt, with the PIN in the Agent's window
/// (ADR-0027, amendment of 2026-12-26). Returns the id of the prompt, which stays open: the list lives as
/// long as it. On a failure the prompt is closed and the text is as for [`pin_flow`].
///
/// # Errors
///
/// As described; never the PIN.
pub(crate) async fn open_passkeys_flow(
    connection: &Connection,
    socket: &Path,
    uid: u32,
) -> Result<PromptId, String> {
    let (prompt, outcome) = open_flow(
        connection,
        socket,
        uid,
        "passkeys",
        ("OpenPasskeyList", None),
        Pins::Window,
        &mut |_, _, _| {},
    )
    .await;
    if let Err(why) = outcome {
        close_passkeys(connection, &prompt).await;
        return Err(why);
    }
    Ok(prompt)
}

/// The passkeys of the list that is open on `prompt`, as the JSON for QML. The names come from websites:
/// they lose the characters that could pass for a part of the page
/// (`the_names_of_a_passkey_reach_the_page_as_plain_text`).
///
/// # Errors
///
/// The Agent's error name: `Denied` once the list is closed.
pub(crate) async fn read_passkeys(
    connection: &Connection,
    prompt: &PromptId,
) -> Result<String, String> {
    let reply = call(connection, "GetPasskeys", &(prompt.as_str(),))
        .await
        .map_err(|e| error_name(&e))?;
    let listed: Vec<(u32, String, String, String, u64)> = reply
        .body()
        .deserialize()
        .map_err(|_| "Unavailable".to_string())?;
    let rows: Vec<serde_json::Value> = listed
        .into_iter()
        .map(|(number, website, name, display_name, created_at)| {
            json!({
                "number": number,
                "website": visible(&website),
                "name": visible(&name),
                "displayName": visible(&display_name),
                "createdAt": created_at,
            })
        })
        .collect();
    Ok(json!(rows).to_string())
}

/// Deletes the passkey `number` of the list that is open on `prompt`.
///
/// # Errors
///
/// The Agent's error name, such as `InvalidArgument` for one that is gone or `Denied` once the list is
/// closed.
pub(crate) async fn delete_passkey(
    connection: &Connection,
    prompt: &PromptId,
    number: u32,
) -> Result<(), String> {
    call(connection, "DeletePasskey", &(prompt.as_str(), number))
        .await
        .map(|_| ())
        .map_err(|e| error_name(&e))
}

/// Closes the list that is open on `prompt`.
pub(crate) async fn close_passkeys(connection: &Connection, prompt: &PromptId) {
    let _ = call(connection, "ClosePrompt", &(prompt.as_str(),)).await;
}

/// Holds the open list of `prompt`: gives `show` its passkeys as JSON and the word for what happened, does
/// what `orders` say, and asks every `poll` whether it is still open. Returns when the page drops its
/// sender or the Agent closed the list; `show` was then given an empty text, so that no name stays on the
/// page (`the_names_leave_the_page_when_the_agent_closes_the_list`).
pub(crate) async fn hold_passkeys(
    connection: &Connection,
    prompt: &PromptId,
    orders: &mpsc::Receiver<ListOrder>,
    poll: Duration,
    show: &mut (dyn FnMut(&str, &str) + Send),
) {
    let mut word = "open".to_string();
    loop {
        match read_passkeys(connection, prompt).await {
            Ok(json) => show(&json, &word),
            Err(_) => break,
        }
        match orders.recv_timeout(poll) {
            Ok(ListOrder::Delete(number)) => {
                word = match delete_passkey(connection, prompt, number).await {
                    Ok(()) => "deleted".to_string(),
                    Err(why) => why,
                };
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    close_passkeys(connection, prompt).await;
    show("", "closed");
}

/// Where the Agent gets the PIN of a call from.
#[derive(Clone, Copy)]
pub(crate) enum Pins<'a> {
    /// It wants none.
    None,
    /// The person typed them on the page: each goes over the PIN socket after an `ExpectPin`.
    Typed(&'a [Zeroizing<Vec<u8>>]),
    /// The Agent's own window asks for it (`AskForPin`), and this program never has it.
    Window,
}

/// Runs `member` (with the argument after the prompt id, if any) on a new prompt of the caller's
/// that `purpose` names, sees to the PIN as `pins` says, hands each
/// `EnrolProgress` step of the prompt to `on_step`, and waits for the prompt's `Result`. `Ok(())`
/// for `success`; otherwise the Agent's error name, or the result and its reason. The prompt is
/// closed in every case.
///
/// # Errors
///
/// As described; never a PIN or anything derived from one.
async fn prompt_flow(
    connection: &Connection,
    socket: &Path,
    uid: u32,
    purpose: &str,
    member: (&str, Option<&str>),
    pins: Pins<'_>,
    on_step: &mut (dyn FnMut(&str, u32, u32) + Send),
) -> Result<(), String> {
    let (prompt, outcome) =
        open_flow(connection, socket, uid, purpose, member, pins, on_step).await;
    let _ = call(connection, "ClosePrompt", &(prompt.as_str(),)).await;
    outcome
}

/// The work of [`prompt_flow`] without closing the prompt, whose id it returns with the outcome.
async fn open_flow(
    connection: &Connection,
    socket: &Path,
    uid: u32,
    purpose: &str,
    member: (&str, Option<&str>),
    pins: Pins<'_>,
    on_step: &mut (dyn FnMut(&str, u32, u32) + Send),
) -> (PromptId, Result<(), String>) {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let session = format!("{}-{nanos}", std::process::id());
    let prompt = PromptId::derive("linuxhello-settings", purpose, &session);
    let outcome = run_flow(
        connection,
        socket,
        uid,
        prompt.as_str(),
        member,
        pins,
        on_step,
    )
    .await;
    (prompt, outcome)
}

/// Opens the prompt `id`, calls `member` on it, sees to the `pins` and waits for the `Result`.
async fn run_flow(
    connection: &Connection,
    socket: &Path,
    uid: u32,
    id: &str,
    member: (&str, Option<&str>),
    pins: Pins<'_>,
    on_step: &mut (dyn FnMut(&str, u32, u32) + Send),
) -> Result<(), String> {
    call(connection, "OpenPrompt", &(id, i64::from(uid)))
        .await
        .map_err(|e| error_name(&e))?;
    call(connection, "Subscribe", &(id,))
        .await
        .map_err(|e| error_name(&e))?;
    act(connection, socket, id, member, pins, on_step).await
}

/// Calls `member` on the open prompt `id`, sees to the `pins` and waits for the `Result`.
async fn act(
    connection: &Connection,
    socket: &Path,
    id: &str,
    (member, argument): (&str, Option<&str>),
    pins: Pins<'_>,
    on_step: &mut (dyn FnMut(&str, u32, u32) + Send),
) -> Result<(), String> {
    // Listen before anything starts, so that neither a step nor the outcome can be missed.
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(AGENT_INTERFACE)
        .build()
        .map_err(|_| "Unavailable".to_string())?;
    let mut heard = MessageStream::for_match_rule(rule, connection, None)
        .await
        .map_err(|e| error_name(&e))?;
    async {
        match argument {
            Some(argument) => call(connection, member, &(id, argument)).await,
            None => call(connection, member, &(id,)).await,
        }
        .map_err(|e| error_name(&e))?;
        match pins {
            Pins::None => {}
            Pins::Typed(pins) => {
                for pin in pins {
                    call(connection, "ExpectPin", &(id,))
                        .await
                        .map_err(|e| error_name(&e))?;
                    if !send_pin(socket, pin)? {
                        return Err("Refused".to_string());
                    }
                }
            }
            Pins::Window => {
                call(connection, "AskForPin", &(id,))
                    .await
                    .map_err(|e| error_name(&e))?;
            }
        }
        let waiting = async {
            while let Some(Ok(message)) = heard.next().await {
                let header = message.header();
                let signal = header.member().map(|m| m.as_str().to_string());
                match signal.as_deref() {
                    Some("Result") => {
                        if let Ok((prompt, result, reason, _seconds)) = message
                            .body()
                            .deserialize::<(String, String, String, u32)>()
                        {
                            if prompt == id {
                                return Some((result, reason));
                            }
                        }
                    }
                    Some("EnrolProgress") => {
                        if let Ok((prompt, step, done, needed)) =
                            message.body().deserialize::<(String, String, u32, u32)>()
                        {
                            if prompt == id {
                                on_step(&step, done, needed);
                            }
                        }
                    }
                    _ => {}
                }
            }
            None
        };
        let timeout = async {
            let window = match pins {
                Pins::Window => WINDOW_WAIT,
                // A first PIN waits for the account password, which polkit asks for in a window of its own.
                _ if member == "SetPin" => WINDOW_WAIT,
                _ => Duration::ZERO,
            };
            async_io::Timer::after(OUTCOME_WAIT + window).await;
            None
        };
        match futures_lite::future::or(waiting, timeout).await {
            Some((result, _)) if result == "success" => Ok(()),
            Some((result, reason)) => Err(format!("{result}: {reason}")),
            None => Err("NoAnswer".to_string()),
        }
    }
    .await
}

/// Tells the Agent that the person has seen their wrong PINs. When it does not answer, the line stays on the page.
pub(crate) async fn forget_wrong_pins(connection: &Connection) {
    let _ = call(connection, "WrongPinsSeen", &()).await;
}

/// How often a running action looks whether the person pressed Cancel.
const STOP_POLL: Duration = Duration::from_millis(100);

/// Waits for `action`, or gives up with `cancelled: ` once `stop` is set. The caller then drops its connection to the bus,
/// and the Agent ends what ran on the prompts of a connection that left.
async fn unless_stopped(
    stop: &AtomicBool,
    action: impl core::future::Future<Output = Result<(), String>>,
) -> Result<(), String> {
    let stopped = async {
        while !stop.load(Ordering::Relaxed) {
            async_io::Timer::after(STOP_POLL).await;
        }
        Err("cancelled: ".to_string())
    };
    futures_lite::future::or(action, stopped).await
}

/// The uid of this process, the subject of a PIN change.
fn my_uid() -> u32 {
    std::os::unix::fs::MetadataExt::uid(
        &std::fs::metadata("/proc/self").unwrap_or_else(|_| std::fs::metadata("/").expect("/")),
    )
}

impl AgentSettings {
    /// Reads everything the page shows, on a thread of its own.
    pub fn refresh(self: Pin<&mut Self>) {
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            let snapshot = futures_lite::future::block_on(async {
                match Connection::system().await {
                    Ok(connection) => read_all(&connection).await,
                    Err(_) => Snapshot {
                        status: "null".into(),
                        pin: "null".into(),
                        rules: "null".into(),
                        policy: "null".into(),
                        user_policy: String::new(),
                        face: "null".into(),
                        fingers: "null".into(),
                        websites: "null".into(),
                        error: "Unavailable".into(),
                    },
                }
            });
            let passkey_file = passkey_file_json(std::env::var_os("HOME").as_deref());
            let _ = qt.queue(move |mut object| {
                object
                    .as_mut()
                    .set_status_json(QString::from(&snapshot.status));
                object.as_mut().set_pin_json(QString::from(&snapshot.pin));
                object
                    .as_mut()
                    .set_rules_json(QString::from(&snapshot.rules));
                object
                    .as_mut()
                    .set_policy_json(QString::from(&snapshot.policy));
                object
                    .as_mut()
                    .set_user_policy(QString::from(&snapshot.user_policy));
                object.as_mut().set_face_json(QString::from(&snapshot.face));
                object
                    .as_mut()
                    .set_fingers_json(QString::from(&snapshot.fingers));
                object
                    .as_mut()
                    .set_websites_json(QString::from(&snapshot.websites));
                object
                    .as_mut()
                    .set_passkey_file_json(QString::from(&passkey_file));
                object.as_mut().set_error(QString::from(&snapshot.error));
            });
        });
    }

    /// Writes the user's own policy layer after the PIN, on a thread of its own, then reads
    /// everything again; says how it ended in `policyResult` (`saved`, or why not).
    pub fn set_user_policy_text(mut self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.as_mut().run_action(
            Self::set_policy_result,
            "saving",
            "saved",
            move |connection, socket| {
                Box::pin(
                    async move { write_policy_flow(connection, socket, my_uid(), &text).await },
                )
            },
        );
        let stop = Arc::clone(&self.stop);
        self.rust_mut().get_mut().window_stop = stop;
    }

    /// Sets the caller's first PIN.
    pub fn set_pin(self: Pin<&mut Self>, new_pin: &QString) {
        self.run_pin(None, Zeroizing::new(new_pin.to_string().into_bytes()));
    }

    /// Changes the caller's PIN.
    pub fn change_pin(self: Pin<&mut Self>, current_pin: &QString, new_pin: &QString) {
        self.run_pin(
            Some(Zeroizing::new(current_pin.to_string().into_bytes())),
            Zeroizing::new(new_pin.to_string().into_bytes()),
        );
    }

    /// Sets up the caller's passkey file after the PIN; `passkeyFileResult` becomes `ready`, or why not.
    pub fn set_passkey_file(self: Pin<&mut Self>, pin: &QString, password: &QString) {
        let pin = Zeroizing::new(pin.to_string().into_bytes());
        let password = Zeroizing::new(password.to_string().into_bytes());
        self.run_action(
            Self::set_passkey_file_result,
            "running",
            "ready",
            move |connection, socket| {
                Box::pin(async move {
                    passkey_file_flow(connection, socket, my_uid(), pin, password).await
                })
            },
        );
    }

    /// Runs a PIN change on a thread of its own and says how it ended in `pinResult`.
    fn run_pin(
        mut self: Pin<&mut Self>,
        current: Option<Zeroizing<Vec<u8>>>,
        new: Zeroizing<Vec<u8>>,
    ) {
        self.as_mut().set_pin_result(QString::from("running"));
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            let socket = PathBuf::from(PIN_SOCKET);
            let result = futures_lite::future::block_on(async {
                let connection = Connection::system().await.map_err(|e| error_name(&e))?;
                pin_flow(&connection, &socket, my_uid(), current, new).await
            });
            let text = match result {
                Ok(()) => "success".to_string(),
                Err(why) => why,
            };
            let _ = qt.queue(move |mut object| {
                object.as_mut().set_pin_result(QString::from(text.as_str()));
                object.as_mut().refresh();
            });
        });
    }

    /// Tests the caller's face once; `faceResult` becomes `recognised`, or why not.
    pub fn test_face(self: Pin<&mut Self>) {
        self.run_action(
            Self::set_face_result,
            "testing",
            "recognised",
            |connection, socket| {
                Box::pin(async move { test_face_flow(connection, socket, my_uid()).await })
            },
        );
    }

    /// Records a face model for the caller; `faceResult` becomes `recorded`, or why not (`round-closed` without an
    /// open round).
    pub fn enrol_face(self: Pin<&mut Self>) {
        self.change(Change::RecordFace);
    }

    /// Deletes the caller's face models; `faceResult` becomes `deleted`, or why not.
    pub fn delete_face(self: Pin<&mut Self>) {
        self.change(Change::DeleteFace);
    }

    /// Records one of the caller's fingers; each step goes to `fingerProgress`, the end to `fingerResult`
    /// (`recorded`, or why not).
    pub fn enrol_finger(mut self: Pin<&mut Self>, finger: &QString) {
        self.as_mut().set_finger_progress(QString::default());
        self.change(Change::RecordFinger(finger.to_string()));
    }

    /// Deletes one of the caller's fingers; `fingerResult` becomes `deleted`, or why not.
    pub fn delete_finger(self: Pin<&mut Self>, finger: &QString) {
        self.change(Change::DeleteFinger(finger.to_string()));
    }

    /// Tests the caller's fingers once; `fingerResult` becomes `recognised`, or why not.
    pub fn test_finger(self: Pin<&mut Self>) {
        self.run_action(
            Self::set_finger_result,
            "testing",
            "recognised",
            |connection, socket| {
                Box::pin(async move { test_finger_flow(connection, socket, my_uid()).await })
            },
        );
    }

    /// The person pressed Done: the next change asks for the PIN again.
    pub fn finish_round(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().get_mut().round = None;
        self.as_mut().set_round_open(false);
        self.as_mut().set_round_result(QString::default());
    }

    /// Shows `text` as the result of `change`, on the finger's or the face's property.
    fn show_change(self: Pin<&mut Self>, change: &Change, text: &str) {
        if change.is_finger() {
            self.set_finger_result(QString::from(text));
        } else {
            self.set_face_result(QString::from(text));
        }
    }

    /// Makes `change` in the open round. Without one, or when it closed meanwhile, the result is `round-closed`
    /// and the page opens a new one.
    fn change(mut self: Pin<&mut Self>, change: Change) {
        self.as_mut().show_change(&change, change.words().0);
        // The round's own flag again: a test in between had one of its own. Cancel, pressed while nothing
        // ran, is not meant for this change.
        let stop = Arc::clone(&self.round_stop);
        stop.store(false, Ordering::Relaxed);
        self.as_mut().rust_mut().get_mut().stop = stop;
        let sent = self
            .round
            .as_ref()
            .is_some_and(|round| round.send(change.clone()).is_ok());
        if !sent {
            self.as_mut().finish_round();
            self.show_change(&change, round::CLOSED);
        }
    }

    /// Opens a round of changes on a thread of its own: the Agent's window asks for the PIN, `roundResult` says how
    /// that went, and each change the page asks for comes after it.
    pub fn open_round(mut self: Pin<&mut Self>) {
        let stop = Arc::new(AtomicBool::new(false));
        let (orders, taken) = mpsc::channel();
        let number = {
            let mut rust = self.as_mut().rust_mut();
            let rust = rust.as_mut().get_mut();
            rust.stop = Arc::clone(&stop);
            rust.round_stop = Arc::clone(&stop);
            rust.round = Some(orders);
            rust.round_number += 1;
            rust.round_number
        };
        self.as_mut().set_round_open(false);
        self.as_mut().set_round_result(QString::from("asking"));
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            let mut tell = |told: Told| {
                let _ = qt.queue(move |mut object| match told {
                    // What an earlier round still says about itself is not for the page any more.
                    Told::Open | Told::Closed | Told::NotOpened(_)
                        if object.round_number != number => {}
                    Told::Open => {
                        object.as_mut().set_round_open(true);
                        object.as_mut().set_round_result(QString::from("open"));
                    }
                    Told::Closed => object.as_mut().finish_round(),
                    Told::NotOpened(why) => {
                        object.as_mut().finish_round();
                        object
                            .as_mut()
                            .set_round_result(QString::from(why.as_str()));
                        // The PIN may be locked or paused now.
                        object.as_mut().refresh();
                    }
                    Told::Step(step, done, needed) => {
                        let text = json!({"step": step, "done": done, "needed": needed});
                        object
                            .as_mut()
                            .set_finger_progress(QString::from(text.to_string().as_str()));
                    }
                    Told::Ended(change, ended) => {
                        let text = ended.err().unwrap_or_else(|| change.words().1.to_string());
                        object.as_mut().show_change(&change, &text);
                        object.as_mut().refresh();
                    }
                });
            };
            futures_lite::future::block_on(async {
                match Connection::system().await {
                    Ok(connection) => {
                        round::hold(
                            &connection,
                            my_uid(),
                            &taken,
                            &stop,
                            round::QUIET,
                            &mut tell,
                        )
                        .await;
                    }
                    Err(why) => tell(Told::NotOpened(error_name(&why))),
                }
            });
        });
    }

    /// Opens the caller's list of passkeys after the PIN: `passkeysJson` holds it until it closes, and
    /// `passkeysResult` says how it went.
    pub fn show_passkeys(mut self: Pin<&mut Self>) {
        let (orders, taken) = mpsc::channel();
        let opening = self.as_mut().next_opening(Some(orders));
        self.as_mut().set_passkeys_result(QString::from("opening"));
        let stop = Arc::new(AtomicBool::new(false));
        self.as_mut().rust_mut().get_mut().window_stop = Arc::clone(&stop);
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            let result = futures_lite::future::block_on(async {
                let connection = Connection::system().await.map_err(|e| error_name(&e))?;
                let socket = PathBuf::from(PIN_SOCKET);
                let asking = open_passkeys_flow(&connection, &socket, my_uid());
                let prompt = round::until_stopped(&stop, asking).await?;
                let mut last = String::new();
                let mut show = |json: &str, word: &str| {
                    if last == format!("{word}{json}") {
                        return;
                    }
                    last = format!("{word}{json}");
                    let (json, word) = (json.to_string(), word.to_string());
                    let _ = qt.queue(move |mut object| {
                        if object.passkeys_opening != opening {
                            return;
                        }
                        object
                            .as_mut()
                            .set_passkeys_json(QString::from(json.as_str()));
                        object
                            .as_mut()
                            .set_passkeys_result(QString::from(word.as_str()));
                        // The websites without the accounts, which the page shows when the list is closed.
                        if word == "deleted" {
                            object.as_mut().refresh();
                        }
                    });
                };
                hold_passkeys(&connection, &prompt, &taken, LIST_POLL, &mut show).await;
                Ok::<(), String>(())
            });
            if let Err(why) = result {
                let _ = qt.queue(move |mut object| {
                    if object.passkeys_opening == opening {
                        object
                            .as_mut()
                            .set_passkeys_result(QString::from(why.as_str()));
                    }
                });
            }
        });
    }

    /// Deletes the passkey with this number from the open list; without an open list it does nothing.
    pub fn delete_passkey(mut self: Pin<&mut Self>, number: i32) {
        let Ok(number) = u32::try_from(number) else {
            return;
        };
        let sent = self
            .as_ref()
            .passkeys
            .as_ref()
            .is_some_and(|orders| orders.send(ListOrder::Delete(number)).is_ok());
        if sent {
            self.as_mut().set_passkeys_result(QString::from("deleting"));
        }
    }

    /// Notes a new opening of the list, whose thread takes `orders`, or with `None` that there is none, and
    /// returns its number. The thread of the one before it ends, and what it still says is dropped.
    fn next_opening(mut self: Pin<&mut Self>, orders: Option<mpsc::Sender<ListOrder>>) -> u64 {
        let mut rust = self.as_mut().rust_mut();
        let rust = rust.as_mut().get_mut();
        rust.passkeys = orders;
        rust.passkeys_opening += 1;
        rust.passkeys_opening
    }

    /// Closes the open list; the names leave the page at once.
    pub fn hide_passkeys(mut self: Pin<&mut Self>) {
        self.as_mut().next_opening(None);
        self.as_mut().set_passkeys_json(QString::default());
        self.as_mut().set_passkeys_result(QString::default());
    }

    /// Starts the reset after a forgotten PIN; `resetResult` becomes `reset`, or why not.
    pub fn reset(self: Pin<&mut Self>) {
        self.run_action(
            Self::set_reset_result,
            "resetting",
            "reset",
            |connection, socket| {
                Box::pin(async move { reset_flow(connection, socket, my_uid()).await })
            },
        );
    }

    /// Ends the PIN lock early; `lockResult` becomes `unlocked`, or why not.
    pub fn end_pin_lock(self: Pin<&mut Self>) {
        self.run_action(
            Self::set_lock_result,
            "unlocking",
            "unlocked",
            |connection, socket| {
                Box::pin(async move { end_pin_lock_flow(connection, socket, my_uid()).await })
            },
        );
    }

    /// The person has seen that somebody typed wrong PINs: the Agent forgets it (`WrongPinsSeen`), and the page reads
    /// everything again.
    pub fn wrong_pins_seen(self: Pin<&mut Self>) {
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            futures_lite::future::block_on(async {
                if let Ok(connection) = Connection::system().await {
                    forget_wrong_pins(&connection).await;
                }
            });
            let _ = qt.queue(|mut object| object.as_mut().refresh());
        });
    }

    /// Ends the recording, the test or whatever else runs now; its result becomes `cancelled: `.
    pub fn cancel(self: Pin<&mut Self>) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Has the desktop open the answer `name` of the project's website; a name that is not on the list of
    /// `answers` opens nothing. When the desktop cannot, `answerAddress` holds the address.
    pub fn open_answer(mut self: Pin<&mut Self>, name: &QString) {
        self.as_mut().set_answer_address(QString::default());
        let Some(address) = answers::address(&name.to_string()) else {
            return;
        };
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            let shown = futures_lite::future::block_on(async {
                answers::must_be_shown(Connection::session().await, &address).await
            });
            if shown {
                let _ = qt.queue(move |object| object.set_answer_address(QString::from(&address)));
            }
        });
    }

    /// Has System Settings show Linux Hello's page `name`. When it cannot, `pageNotOpened` holds the name.
    pub fn open_page(mut self: Pin<&mut Self>, name: &QString) {
        self.as_mut().set_page_not_opened(QString::default());
        let name = name.to_string();
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            let opened = futures_lite::future::block_on(async {
                pages::opens(Connection::session().await, &name).await
            });
            if !opened {
                let _ = qt.queue(move |object| object.set_page_not_opened(QString::from(&name)));
            }
        });
    }

    /// Runs one action on a thread of its own: the result property that `set_result` sets is
    /// `running` while it runs, then `done` or why it failed, and the page reads everything again.
    fn run_action<F>(
        mut self: Pin<&mut Self>,
        set_result: fn(Pin<&mut Self>, QString),
        running: &'static str,
        done: &'static str,
        action: F,
    ) where
        F: for<'a> FnOnce(
                &'a Connection,
                &'a Path,
            ) -> core::pin::Pin<
                Box<dyn core::future::Future<Output = Result<(), String>> + Send + 'a>,
            > + Send
            + 'static,
    {
        set_result(self.as_mut(), QString::from(running));
        let stop = Arc::new(AtomicBool::new(false));
        self.as_mut().rust_mut().get_mut().stop = Arc::clone(&stop);
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            let socket = PathBuf::from(PIN_SOCKET);
            let result = futures_lite::future::block_on(async {
                let connection = Connection::system().await.map_err(|e| error_name(&e))?;
                unless_stopped(&stop, action(&connection, &socket)).await
            });
            let text = match result {
                Ok(()) => done.to_string(),
                Err(why) => why,
            };
            let _ = qt.queue(move |mut object| {
                set_result(object.as_mut(), QString::from(text.as_str()));
                object.as_mut().refresh();
            });
        });
    }
}

#[cfg(test)]
mod tests;
