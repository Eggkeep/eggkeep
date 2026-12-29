//! The Rust behind the `PasskeyRequest` QML object, through which the prompt window shows and
//! answers a waiting passkey request (#646, a part of #175; ADR-0034, point 3).
//!
//! In plain words: a website asks for a passkey, and the Agent starts a small window that names the
//! website. This object is that window's only way to the Agent. `load()` asks which request waits
//! (`GetPasskeyRequest`) and gives QML the website as the Agent names it, and nothing else
//! (`the_window_shows_the_website_the_agent_names`). When several passkeys fit, `load()` also asks for
//! their accounts (`GetPasskeyAccounts`) and `accountsJson` lists them; `choose(number)` reports the one the
//! person picked (`ChoosePasskeyAccount`), and `chosen` then says which
//! (`the_choice_names_the_request_that_was_shown`; ADR-0020, amendment of 2026-12-23). The names are text a
//! website once sent: a character that is not visible or turns the writing direction is left out
//! (`an_account_name_cannot_hide_or_turn_text`). `askMethods()` asks what can answer the request
//! now (`GetPasskeyMethods`): `fingerprint` is true only while the reader runs, and `pin` when the
//! request takes one (`the_methods_are_the_ones_the_agent_names`). `refuse()` says that the person refused
//! (`RefusePasskeyRequest`). `sendPin(pin)` announces a PIN (`ExpectPasskeyPin`) and then sends it on
//! the Agent's PIN socket, never on the bus (ADR-0021,
//! `the_pin_is_announced_for_the_shown_request_and_sent_only_over_the_pin_socket`).
//!
//! The same window asks for the PIN when a settings page needs it (`AskForPin`; ADR-0034, amendment of
//! 2026-12-29; #878). When no passkey request waits, `load()` asks for that question (`GetPinRequest`), and
//! `pinReason` is then the Agent's code of what the PIN is for
//! (`the_window_shows_the_question_of_a_page_when_no_passkey_waits`). The PIN and the refusal go to
//! `ExpectRequestedPin` and `RefusePinRequest`. The question has a new number after a wrong PIN:
//! `askMethods()` then sets `pinWrong`, and `phase` is `waiting` again
//! (`a_new_number_says_that_the_pin_was_wrong`).
//!
//! Both answers carry the number of the request that was shown, so an answer to a request that has
//! ended never reaches the next one (`a_refusal_names_the_request_that_was_shown`). The object
//! decides nothing: the Agent checks the PIN, and it answers only the window it started.
//!
//! `phase` tells QML how far the request is: empty before `load()`, `waiting`, `sending`, `sent`,
//! `refused`, or `failed` when nothing waits or the Agent did not take the answer. `sent` does not
//! say that the PIN was right: the Agent stops the window when the request ends.
//!
//! Every call runs on a thread of its own; the window never waits on the bus.
//!
//! C4 component: `agentLink` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

use core::pin::Pin;
use std::path::Path;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use linuxhello_dbus::{passkey_notice, AuthMethod, FINGERPRINT_STARTING};
use zbus::Connection;
use zeroize::Zeroizing;

use crate::bridge::qobject::PasskeyRequest;
use crate::settings::{call, error_name, send_pin, PIN_SOCKET};

mod colours;

/// The Rust side of `PasskeyRequest`.
pub struct PasskeyRequestRust {
    /// The website of the shown request, as the Agent names it; empty when none is shown.
    pub(crate) website: QString,
    /// How far the request is; see the module's documentation.
    pub(crate) phase: QString,
    /// Whether the fingerprint reader waits for a finger for the shown request, as last answered.
    pub(crate) fingerprint: bool,
    /// Whether the reader is being started for it, so that a touch is still lost.
    pub(crate) fingerprint_starting: bool,
    /// Whether the shown request takes a PIN, as last answered.
    pub(crate) pin: bool,
    /// The accounts the person must pick one of, as a JSON list of objects with `name`,
    /// `displayName` and `createdAt`; empty text when there is nothing to pick.
    pub(crate) accounts_json: QString,
    /// The place of the picked account in that list; -1 before the choice.
    pub(crate) chosen: i32,
    /// Whether to remind the person to make a second passkey for this website elsewhere.
    pub(crate) second_passkey: bool,
    /// Whether the website wants to make a new passkey, and not to use one.
    pub(crate) new_passkey: bool,
    /// Whether the request takes no PIN because every PIN on the computer is paused for this person.
    pub(crate) pin_paused: bool,
    /// The code of what the PIN is for when a settings page asks for it (`linuxhello_dbus::pin_reason`); empty
    /// for a passkey request.
    pub(crate) pin_reason: QString,
    /// Whether the last PIN for the question of a settings page was wrong.
    pub(crate) pin_wrong: bool,
    /// The colours of the person's desktop, as a JSON object by the names of Qt's `SystemPalette`; empty when
    /// the window must use its own (ADR-0034, amendment of 2026-12-28).
    pub(crate) colours_json: QString,
    /// The shown request, which every answer names.
    request: Option<Shown>,
}

/// What the window shows: whose question it is, and its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    /// A passkey request.
    Passkey(u64),
    /// The question of a settings page for the PIN.
    Page(u64),
}

impl Default for PasskeyRequestRust {
    /// No request is shown and nothing is chosen.
    fn default() -> Self {
        Self {
            website: QString::default(),
            phase: QString::default(),
            fingerprint: false,
            fingerprint_starting: false,
            pin: false,
            accounts_json: QString::default(),
            chosen: -1,
            second_passkey: false,
            new_passkey: false,
            pin_paused: false,
            pin_reason: QString::default(),
            pin_wrong: false,
            colours_json: QString::default(),
            request: None,
        }
    }
}

/// The request that waits for the caller's window: its number and the website.
///
/// # Errors
///
/// The Agent's error name; `Denied` when no request waits.
pub(crate) async fn waiting(connection: &Connection) -> Result<(u64, String), String> {
    let reply = call(connection, "GetPasskeyRequest", &())
        .await
        .map_err(|e| error_name(&e))?;
    reply.body().deserialize().map_err(|e| error_name(&e))
}

/// The question of a settings page that waits for the caller's window: its number and the code of what the PIN
/// is for.
///
/// # Errors
///
/// The Agent's error name; `Denied` when no question waits (any more).
pub(crate) async fn page_question(connection: &Connection) -> Result<(u64, String), String> {
    let reply = call(connection, "GetPinRequest", &())
        .await
        .map_err(|e| error_name(&e))?;
    reply.body().deserialize().map_err(|e| error_name(&e))
}

/// `name` without the characters that are not visible or that turn the writing direction, with which
/// a name could pass for another one or for a part of the window.
pub(crate) fn visible(name: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
    };
    name.chars().filter(|c| !hidden(*c)).collect()
}

/// The accounts of request `request` that the person can pick, as the JSON list QML shows; empty
/// text when there is nothing to pick. The place in the list is the number the Agent gave.
///
/// # Errors
///
/// The Agent's error name, or `Unreadable` for a list that does not count up from 0: a choice from
/// it could name another account than the one the person sees.
pub(crate) async fn accounts(connection: &Connection, request: u64) -> Result<String, String> {
    let reply = call(connection, "GetPasskeyAccounts", &(request,))
        .await
        .map_err(|e| error_name(&e))?;
    let rows: Vec<(u32, String, String, u64)> =
        reply.body().deserialize().map_err(|e| error_name(&e))?;
    if rows.is_empty() {
        return Ok(String::new());
    }
    let mut list = Vec::with_capacity(rows.len());
    for (place, (number, name, display_name, created_at)) in (0_u32..).zip(rows) {
        if number != place {
            return Err("Unreadable".to_string());
        }
        list.push(serde_json::json!({
            "name": visible(&name),
            "displayName": visible(&display_name),
            "createdAt": created_at,
        }));
    }
    Ok(serde_json::Value::Array(list).to_string())
}

/// What the Agent wants said with a request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Notices {
    /// The website wants to make a new passkey.
    pub(crate) new_passkey: bool,
    /// The person should make a second one elsewhere.
    pub(crate) second_passkey: bool,
    /// The request takes no PIN, because it is paused (P-36).
    pub(crate) pin_paused: bool,
}

/// What the Agent wants said with request `request`. A question
/// the Agent refuses, and a code this window does not know, show nothing: a notice never stops a
/// passkey (`without_the_notices_the_window_asks_as_usual`; ADR-0018, amendment of 2026-12-23).
pub(crate) async fn notices(connection: &Connection, request: u64) -> Notices {
    let codes: Vec<String> = match call(connection, "GetPasskeyNotices", &(request,)).await {
        Ok(reply) => reply.body().deserialize().unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let says = |notice: &str| codes.iter().any(|code| code == notice);
    Notices {
        new_passkey: says(passkey_notice::NEW_PASSKEY),
        second_passkey: says(passkey_notice::SECOND_PASSKEY),
        pin_paused: says(passkey_notice::PIN_PAUSED),
    }
}

/// Tells the Agent that the person picked account `account` for request `request`.
///
/// # Errors
///
/// The Agent's error name; `Denied` when that request does not wait any more.
pub(crate) async fn choose_account(
    connection: &Connection,
    request: u64,
    account: u32,
) -> Result<(), String> {
    call(connection, "ChoosePasskeyAccount", &(request, account))
        .await
        .map(|_| ())
        .map_err(|e| error_name(&e))
}

/// What the window may offer for a request now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Offered {
    /// The reader waits for a finger.
    pub(crate) fingerprint: bool,
    /// The reader is being started.
    pub(crate) fingerprint_starting: bool,
    /// The request takes a PIN.
    pub(crate) pin: bool,
}

/// Whether a touch and whether a PIN can answer request `request` now. A question the Agent refuses
/// offers neither (`an_agent_that_refuses_the_question_offers_nothing`), and a method this window
/// does not know is left out.
pub(crate) async fn methods(connection: &Connection, request: u64) -> Offered {
    let named: Vec<String> = match call(connection, "GetPasskeyMethods", &(request,)).await {
        Ok(reply) => reply.body().deserialize().unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let has = |method: &str| named.iter().any(|name| name == method);
    Offered {
        fingerprint: has(AuthMethod::Fingerprint.as_wire()),
        fingerprint_starting: has(FINGERPRINT_STARTING),
        pin: has(AuthMethod::Pin.as_wire()),
    }
}

/// Tells the Agent that the person refused what is shown.
///
/// # Errors
///
/// The Agent's error name; `Denied` when that request does not wait any more.
pub(crate) async fn refuse_request(connection: &Connection, shown: Shown) -> Result<(), String> {
    let (member, request) = match shown {
        Shown::Passkey(request) => ("RefusePasskeyRequest", request),
        Shown::Page(request) => ("RefusePinRequest", request),
    };
    call(connection, member, &(request,))
        .await
        .map(|_| ())
        .map_err(|e| error_name(&e))
}

/// Announces a PIN for what is shown and sends it on the PIN socket at `socket`. A refused
/// announcement sends nothing (`no_pin_is_sent_when_the_agent_refuses_the_announcement`).
///
/// # Errors
///
/// The Agent's error name, or `Refused` when the socket did not take the PIN; never the PIN.
pub(crate) async fn answer_with_pin(
    connection: &Connection,
    socket: &Path,
    shown: Shown,
    pin: &Zeroizing<Vec<u8>>,
) -> Result<(), String> {
    let (member, request) = match shown {
        Shown::Passkey(request) => ("ExpectPasskeyPin", request),
        Shown::Page(request) => ("ExpectRequestedPin", request),
    };
    call(connection, member, &(request,))
        .await
        .map_err(|e| error_name(&e))?;
    if send_pin(socket, pin)? {
        Ok(())
    } else {
        Err("Refused".to_string())
    }
}

/// Runs `work` on a connection to the system bus, on this thread.
fn on_system_bus<T>(work: impl AsyncFnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
    futures_lite::future::block_on(async {
        let connection = Connection::system().await.map_err(|e| error_name(&e))?;
        work(&connection).await
    })
}

/// All that the window shows, as the Agent told it.
struct Loaded {
    /// Whose question it is.
    shown: Shown,
    /// The website of a passkey request.
    website: String,
    /// The accounts of a passkey request.
    accounts: String,
    /// The notices of a passkey request.
    notices: Notices,
    /// The code of what the PIN is for, for the question of a settings page.
    reason: String,
}

/// What waits for the caller's window: a passkey request, or else the question of a settings page. A person has
/// one of them at a time.
///
/// # Errors
///
/// The Agent's error name; `Denied` when nothing waits.
async fn load_all(connection: &Connection) -> Result<Loaded, String> {
    match waiting(connection).await {
        Ok((request, website)) => Ok(Loaded {
            shown: Shown::Passkey(request),
            website,
            accounts: accounts(connection, request).await?,
            notices: notices(connection, request).await,
            reason: String::new(),
        }),
        Err(refused) if refused == "Denied" => {
            let (request, reason) = page_question(connection).await?;
            Ok(Loaded {
                shown: Shown::Page(request),
                website: String::new(),
                accounts: String::new(),
                notices: Notices::default(),
                reason,
            })
        }
        Err(other) => Err(other),
    }
}

/// How the question of a settings page stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Standing {
    /// It still waits for the PIN, or for the answer about one.
    Same,
    /// The PIN was wrong, and it goes on under this number.
    Again(u64),
    /// It has ended, or nobody can say.
    Ended,
}

/// How question `request` of a settings page stands now.
pub(crate) async fn standing(connection: &Connection, request: u64) -> Standing {
    match page_question(connection).await {
        Ok((now, _)) if now == request => Standing::Same,
        Ok((now, _)) => Standing::Again(now),
        Err(_) => Standing::Ended,
    }
}

impl PasskeyRequest {
    /// Asks the Agent which request the window must show.
    pub fn load(self: Pin<&mut Self>) {
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            let found = on_system_bus(load_all);
            let desktop = colours::desktop();
            let _ = qt.queue(move |mut object| {
                object.as_mut().set_colours_json(QString::from(&desktop));
                let Ok(found) = found else {
                    object.set_phase(QString::from("failed"));
                    return;
                };
                object.as_mut().rust_mut().get_mut().request = Some(found.shown);
                object.as_mut().set_website(QString::from(&found.website));
                object
                    .as_mut()
                    .set_accounts_json(QString::from(&found.accounts));
                object
                    .as_mut()
                    .set_second_passkey(found.notices.second_passkey);
                object.as_mut().set_new_passkey(found.notices.new_passkey);
                object.as_mut().set_pin_paused(found.notices.pin_paused);
                object.as_mut().set_pin_reason(QString::from(&found.reason));
                // The question of a page takes a PIN and nothing else.
                object
                    .as_mut()
                    .set_pin(matches!(found.shown, Shown::Page(_)));
                object.as_mut().set_phase(QString::from("waiting"));
            });
        });
    }

    /// Reports the account the person picked, by its place in `accountsJson`. `chosen` names it once
    /// the Agent has taken the choice; `phase` stays `waiting`, or becomes `failed`.
    pub fn choose(self: Pin<&mut Self>, account: i32) {
        let (Some(Shown::Passkey(request)), Ok(number)) =
            (self.rust().request, u32::try_from(account))
        else {
            return;
        };
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            let taken =
                on_system_bus(async |connection| choose_account(connection, request, number).await);
            let _ = qt.queue(move |object| match taken {
                Ok(()) => object.set_chosen(account),
                Err(_) => object.set_phase(QString::from("failed")),
            });
        });
    }

    /// Asks which methods can answer the shown request now, for `fingerprint`, `fingerprint_starting` and `pin`.
    /// For the question of a settings page it asks how the question stands: after a wrong PIN `pinWrong` is set
    /// and `phase` is `waiting` again, and `failed` when the question has ended.
    pub fn ask_methods(self: Pin<&mut Self>) {
        let request = match self.rust().request {
            Some(Shown::Passkey(request)) => request,
            Some(Shown::Page(request)) => return self.ask_standing(request),
            None => return,
        };
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            let offered = on_system_bus(async |connection| Ok(methods(connection, request).await))
                .unwrap_or_default();
            let _ = qt.queue(move |mut object| {
                object.as_mut().set_fingerprint(offered.fingerprint);
                object
                    .as_mut()
                    .set_fingerprint_starting(offered.fingerprint_starting);
                object.as_mut().set_pin(offered.pin);
            });
        });
    }

    /// The part of [`Self::ask_methods`] for question `request` of a settings page.
    fn ask_standing(self: Pin<&mut Self>, request: u64) {
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            let now = on_system_bus(async |connection| Ok(standing(connection, request).await))
                .unwrap_or(Standing::Ended);
            let _ = qt.queue(move |mut object| {
                // An answer that is older than the question on the screen says nothing about it.
                if object.rust().request != Some(Shown::Page(request)) {
                    return;
                }
                match now {
                    Standing::Same => {}
                    Standing::Again(number) => {
                        object.as_mut().rust_mut().get_mut().request = Some(Shown::Page(number));
                        object.as_mut().set_pin_wrong(true);
                        object.set_phase(QString::from("waiting"));
                    }
                    Standing::Ended => object.set_phase(QString::from("failed")),
                }
            });
        });
    }

    /// Says that the person refused the shown request; `phase` becomes `refused`.
    pub fn refuse(self: Pin<&mut Self>) {
        self.answer("refused", |request| {
            on_system_bus(async |connection| refuse_request(connection, request).await)
        });
    }

    /// Sends the PIN the person typed for the shown request; `phase` becomes `sent`.
    pub fn send_pin(self: Pin<&mut Self>, pin: &QString) {
        let pin = Zeroizing::new(pin.to_string().into_bytes());
        self.answer("sent", move |request| {
            on_system_bus(async |connection| {
                answer_with_pin(connection, Path::new(PIN_SOCKET), request, &pin).await
            })
        });
    }

    /// Runs `work` for the shown request on a thread of its own: `phase` is `sending` meanwhile,
    /// then `done`, or `failed`. Without a shown request nothing is sent.
    fn answer(
        mut self: Pin<&mut Self>,
        done: &'static str,
        work: impl FnOnce(Shown) -> Result<(), String> + Send + 'static,
    ) {
        let Some(request) = self.rust().request else {
            self.set_phase(QString::from("failed"));
            return;
        };
        self.as_mut().set_phase(QString::from("sending"));
        let qt = self.qt_thread();
        std::thread::spawn(move || {
            let phase = if work(request).is_ok() {
                done
            } else {
                "failed"
            };
            let _ = qt.queue(move |object| object.set_phase(QString::from(phase)));
        });
    }
}

#[cfg(test)]
mod tests;
