//! `linuxhello-ctl notify`: one desktop notification after login for what the person should act
//! on, because a sign-in screen closes the moment the sign-in succeeds and nobody reads "Your PIN
//! expires in 5 days" there (linux-hello#324).
//!
//! The desktop starts it once per session from its autostart entry
//! (`plasma/autostart/linuxhello-notify.desktop`); no screen part starts it. It asks the Agent for
//! the caller's conditions (`GetStatus`, ADR-0024), picks `pin-expires-soon`, `pin-expired`,
//! `pin-paused`, `pin-pause-near` (#848) and every `severe` condition, and hands each to the desktop's notification service
//! (`org.freedesktop.Notifications` on the session bus) in its own words, chosen by code: the
//! number comes from the code's parameter, never from the Agent's sentence (ADR-0024, amendment of
//! 2026-11-22). An unknown severe code shows the Agent's sentence. It starts no program
//! (ADR-0026) and shows nothing when the Agent does not answer. A notification about wrong PINs ends with a
//! link to its answer on the website, where the desktop shows links and opens them itself (#853).
//! One about a paused PIN also names the button that ends the pause, if this person may still use it and the
//! settings pages are installed (#871); a file that they bring along, the only file it reads, says so.
//!
//! That somebody typed wrong PINs for this person (`wrong-pins`, #792) is said once, after the sign-in or an unlock;
//! the Agent then hears that it was told (`WrongPinsTold`).
//!
//! With `--stay`, as the autostart entry starts it, it then stays open and asks the Agent again each
//! time the screen is unlocked, because that is when a person comes back to a computer at which somebody
//! may have typed wrong PINs (#850). Then it says only that every PIN is paused or soon will be, each of
//! the two once, and that somebody typed wrong PINs. It hears of the unlock from the desktop (`ActiveChanged` of
//! `org.freedesktop.ScreenSaver` on the session bus), asks nothing in between, and ends with the
//! session bus.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use futures_lite::StreamExt;
use linuxhello_dbus::status::{
    days_of_pin_expires_soon, minutes_of_pin_paused, split_code, tries_of_pin_pause_near,
    wrong_pins_of, PIN_EXPIRED, PIN_EXPIRES_SOON, PIN_PAUSED, PIN_PAUSED_WAY_OUT, PIN_PAUSE_NEAR,
};
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, Variant};

use crate::ask::{self, Reported};
use crate::probe::Host;

/// The most notifications one run shows.
const MAX_NOTIFICATIONS: usize = 3;

/// How long the notification service may take to answer.
const ANSWER_WAIT: Duration = Duration::from_secs(5);

/// The answer on the website about a paused PIN: the page and the anchor that the settings page links to
/// (`the_link_is_one_that_the_windows_open_too`).
const PIN_PAUSED_ANSWER: &str = "https://linuxhello.github.io/questions.html#pin-paused";

/// What a notification service that shows links in the text names among its capabilities.
const SHOWS_LINKS: &str = "body-hyperlinks";

/// The name and the interface of the desktop's screen locker on the session bus.
const SCREEN_LOCKER: &str = "org.freedesktop.ScreenSaver";

/// One notification: its title, its text and whether it is urgent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// The title.
    pub summary: String,
    /// The text.
    pub body: String,
    /// `true` for a severe condition, shown as critical.
    pub urgent: bool,
    /// The page that answers what it asks, for a link after the text; only for a text that is ours,
    /// never for the Agent's sentence (`other_notifications_have_no_link`).
    pub answer: Option<&'static str>,
}

/// Where notifications go: the desktop's notification service, or a stand-in in a test.
pub trait Notifier {
    /// Shows `note`; whether the service took it.
    fn show(&mut self, note: &Note) -> bool;
}

/// What a notification about wrong PINs asks at its end. It names nobody: the TPM counts for everybody
/// on the computer together (ADR-0024, amendment of 2026-12-28).
const NOT_YOU: &str = "Was that not you? Then somebody may have tried your PIN.";

/// A pause of `minutes` in words: whole minutes, or from two hours on whole hours, rounded up, because
/// the time is the longest it can take (`a_long_pause_is_said_in_hours`).
fn pause_in_words(minutes: u64) -> String {
    match minutes {
        1 => "1 minute".to_string(),
        2..=119 => format!("{minutes} minutes"),
        _ => format!("{} hours", minutes.div_ceil(60)),
    }
}

/// The file that the settings pages bring along: their category in the system settings. Without it there is
/// no page to send anybody to.
const SETTINGS_PAGES: &str = "/usr/share/systemsettings/categories/settings-linuxhello.desktop";

/// How to end a pause at once, in the words of the settings page.
const PAUSE_WAY_OUT: &str = "To use it now, open Linux Hello in the system settings, choose PIN and press \"Unlock the PIN now\". It asks for your account password.";

/// Whether this computer has the settings page that ends a pause.
fn has_settings_pages(host: &dyn Host) -> bool {
    host.read(Path::new(SETTINGS_PAGES)).is_some()
}

/// The notification for `condition`, or `None` when it is not one to show after login. `pages` says whether
/// the settings pages are installed.
fn note_for(condition: &Reported, pages: bool) -> Option<Note> {
    let (base, _) = split_code(&condition.code);
    if base == PIN_EXPIRES_SOON {
        let days = days_of_pin_expires_soon(&condition.code)?;
        let when = if days == 1 {
            "tomorrow".to_string()
        } else {
            format!("in {days} days")
        };
        return Some(Note {
            summary: "Your PIN expires soon".to_string(),
            body: format!(
                "Your Linux Hello PIN expires {when}. It keeps working, but change it before then."
            ),
            urgent: false,
            answer: None,
        });
    }
    if base == PIN_EXPIRED {
        return Some(Note {
            summary: "Your PIN has expired".to_string(),
            body: "Your Linux Hello PIN has expired. It still works, but change it now."
                .to_string(),
            urgent: false,
            answer: None,
        });
    }
    if base == PIN_PAUSED {
        let time = pause_in_words(minutes_of_pin_paused(&condition.code)?);
        // The Agent says who may still end the pause; its sentence is read for that alone (#871).
        let way_out = if pages && condition.sentence.ends_with(PIN_PAUSED_WAY_OUT) {
            format!(" {PAUSE_WAY_OUT}")
        } else {
            String::new()
        };
        return Some(Note {
            summary: "Too many wrong PINs on this computer".to_string(),
            body: format!(
                "Your PIN is paused to protect the computer's security chip. You can use it again in at most {time}.{way_out} {NOT_YOU}"
            ),
            urgent: false,
            answer: Some(PIN_PAUSED_ANSWER),
        });
    }
    if base == PIN_PAUSE_NEAR {
        let tries = tries_of_pin_pause_near(&condition.code)?;
        return Some(Note {
            summary: "Many wrong PINs on this computer".to_string(),
            body: format!("After {tries} more, every PIN on it is paused for a while. {NOT_YOU}"),
            urgent: false,
            answer: Some(PIN_PAUSED_ANSWER),
        });
    }
    (condition.severity == "severe").then(|| Note {
        summary: "Linux Hello needs attention".to_string(),
        body: condition.sentence.clone(),
        urgent: true,
        answer: None,
    })
}

/// The notifications for `conditions`, at most three, severe ones first
/// (`a_pin_that_expires_soon_gives_one_notification`, `only_what_to_act_on_is_notified`,
/// `a_paused_pin_gives_one_notification_after_the_sign_in`). `pages` says whether the settings pages are
/// installed: only then a paused PIN names the way out there (`a_paused_pin_names_the_way_out_where_there_is_one`).
pub fn notes_for(conditions: &[Reported], pages: bool) -> Vec<Note> {
    let mut notes: Vec<Note> = conditions
        .iter()
        .filter_map(|condition| note_for(condition, pages))
        .collect();
    notes.sort_by_key(|note| !note.urgent);
    notes.truncate(MAX_NOTIFICATIONS);
    notes
}

/// How long ago `seconds` is, in words, rounded down (`the_last_wrong_pin_is_said_in_minutes_hours_or_days`).
/// A time of day would need the person's time zone, and a date when it was yesterday.
fn ago_in_words(seconds: u64) -> String {
    let (number, unit) = match seconds {
        0..=59 => return "less than a minute ago".to_string(),
        60..=7199 => (seconds / 60, "minute"),
        7200..=172_799 => (seconds / 3600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{number} {unit}{} ago", if number == 1 { "" } else { "s" })
}

/// The notification about wrong PINs that nobody told the person about yet, at time `now`. The Agent marks what
/// it has not heard to be told as a warning.
fn wrong_pins_note(conditions: &[Reported], now: u64, pages: bool) -> Option<Note> {
    let (number, _, last) = conditions
        .iter()
        .filter(|condition| condition.severity == "warning")
        .find_map(|condition| wrong_pins_of(&condition.code))?;
    let ago = ago_in_words(now.saturating_sub(last));
    let where_to_look = if pages {
        " Linux Hello in the system settings shows when."
    } else {
        ""
    };
    Some(Note {
        summary: "Somebody typed wrong PINs".to_string(),
        body: format!(
            "{number} wrong PINs were typed for your account, the last one {ago}. Was that not you? If somebody may have seen your PIN, choose a new one.{where_to_look}"
        ),
        urgent: false,
        answer: None,
    })
}

/// Shows [`wrong_pins_note`], if there is one, and tells the Agent that it was shown. `false` when the desktop did
/// not take it: the Agent then hears nothing, and the next sign-in or unlock tries again
/// (`wrong_pins_are_said_once`).
fn tell_wrong_pins(conditions: &[Reported], host: &dyn Host, notifier: &mut dyn Notifier) -> bool {
    let Some(note) = wrong_pins_note(conditions, host.now(), has_settings_pages(host)) else {
        return true;
    };
    let shown = notifier.show(&note);
    if shown {
        host.wrong_pins_told();
    }
    shown
}

/// How far wrong PINs have used up the TPM's tries, as the Agent's conditions say it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Used {
    /// Neither code is there.
    #[default]
    Few,
    /// `pin-pause-near`: few tries are left before every PIN is paused.
    Many,
    /// `pin-paused`: every PIN is paused.
    TooMany,
}

impl Used {
    /// What the condition `code` says about it.
    fn of(code: &str) -> Self {
        match split_code(code).0 {
            PIN_PAUSED => Self::TooMany,
            PIN_PAUSE_NEAR => Self::Many,
            _ => Self::Few,
        }
    }

    /// The most that `conditions` say about it, and the condition that says it.
    fn worst(conditions: &[Reported]) -> (Self, Option<&Reported>) {
        let worst = conditions.iter().max_by_key(|c| Self::of(&c.code));
        (worst.map_or(Self::Few, |c| Self::of(&c.code)), worst)
    }
}

/// What a person was told in this session about wrong PINs on this computer.
#[derive(Default)]
struct Told(Used);

impl Told {
    /// Asks the Agent and shows what is worse than what was told before
    /// (`an_unlock_says_once_that_the_pin_is_paused`, `a_falling_count_is_not_said_again`). Without an
    /// answer, and when the desktop refuses the notification, the next unlock tries again
    /// (`a_warning_the_desktop_did_not_take_is_said_at_the_next_unlock`).
    fn after_an_unlock(&mut self, host: &dyn Host, notifier: &mut dyn Notifier) {
        let Some(conditions) = ask::get_status(host) else {
            return;
        };
        tell_wrong_pins(&conditions, host, notifier);
        let (now, worst) = Used::worst(&conditions);
        if now > self.0 {
            let shown = worst
                .and_then(|condition| note_for(condition, has_settings_pages(host)))
                .is_some_and(|note| notifier.show(&note));
            if !shown {
                return;
            }
        }
        self.0 = now;
    }
}

/// Runs `notify --stay`: what [`run`] does, and then the same question at each unlock of the screen
/// until the session bus closes. Returns 1 when the session bus cannot be reached, otherwise what
/// [`run`] returned.
pub fn stay(host: &dyn Host, notifier: &mut SessionNotifier) -> u8 {
    // Listens first, so that no unlock during the first question is missed.
    let unlocks = futures_lite::future::block_on(notifier.unlocks());
    let conditions = ask::get_status(host);
    let code = show_all(conditions.as_deref(), host, notifier);
    let Ok(mut unlocks) = unlocks else {
        return 1;
    };
    // Only what was shown counts as told; a refused notification is said at the next unlock.
    let mut told = Told::default();
    if code == 0 {
        told.0 = Used::worst(conditions.as_deref().unwrap_or_default()).0;
    }
    while futures_lite::future::block_on(unlocks.next()) {
        told.after_an_unlock(host, notifier);
    }
    code
}

/// The unlocks of the screen, as the desktop tells them on the session bus.
struct Unlocks {
    /// The signals of the desktop's screen locker.
    signals: MessageStream,
    /// Kept so that the signals keep coming.
    _connection: Connection,
}

impl Unlocks {
    /// Waits for the next unlock; `false` when the bus has closed. A lock is not one
    /// (`the_screens_unlock_is_heard_and_its_lock_is_not`).
    async fn next(&mut self) -> bool {
        while let Some(signal) = self.signals.next().await {
            let Ok(signal) = signal else { continue };
            if matches!(signal.body().deserialize::<bool>(), Ok(false)) {
                return true;
            }
        }
        false
    }
}

/// Runs `notify`: asks the Agent through `host` and shows what to act on through `notifier`.
/// Returns 0 when everything there was to show was shown (also when there was nothing), 1 when
/// the Agent did not answer or the service refused a notification.
pub fn run(host: &dyn Host, notifier: &mut dyn Notifier) -> u8 {
    let conditions = ask::get_status(host);
    show_all(conditions.as_deref(), host, notifier)
}

/// Shows what to act on of `conditions`, the Agent's answer, through `notifier`; returns what [`run`]
/// returns.
fn show_all(conditions: Option<&[Reported]>, host: &dyn Host, notifier: &mut dyn Notifier) -> u8 {
    let Some(conditions) = conditions else {
        return 1;
    };
    let mut code = 0;
    for note in notes_for(conditions, has_settings_pages(host)) {
        if !notifier.show(&note) {
            code = 1;
        }
    }
    if !tell_wrong_pins(conditions, host, notifier) {
        code = 1;
    }
    code
}

/// The desktop's notification service on the person's session bus.
#[derive(Default)]
pub struct SessionNotifier {
    /// The address of the bus to use, or `None` for the session bus; tests give their own.
    address: Option<String>,
}

impl SessionNotifier {
    /// The service on the bus at `address`, for tests.
    #[cfg(test)]
    pub fn on_bus(address: impl Into<String>) -> Self {
        Self {
            address: Some(address.into()),
        }
    }

    /// A connection to the session bus.
    async fn connect(&self) -> zbus::Result<Connection> {
        let builder = match &self.address {
            Some(address) => zbus::connection::Builder::address(address.as_str()),
            None => zbus::connection::Builder::session(),
        };
        builder.method_timeout(ANSWER_WAIT).build().await
    }

    /// Starts to listen for unlocks of the screen.
    async fn unlocks(&self) -> zbus::Result<Unlocks> {
        let connection = self.connect().await?;
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(SCREEN_LOCKER)
            .interface(SCREEN_LOCKER)
            .member("ActiveChanged")
            .build()?;
        let signals = MessageStream::for_match_rule(rule, &connection, None).await?;
        Ok(Unlocks {
            signals,
            _connection: connection,
        })
    }

    /// Sends `note` with `Notify`; whether it was taken.
    async fn send(&self, note: &Note) -> bool {
        let Ok(connection) = self.connect().await else {
            return false;
        };
        let mut body = note.body.clone();
        if let Some(answer) = note.answer {
            if shows_links(&connection).await {
                body = format!("{body} <a href=\"{answer}\">More information</a>");
            }
        }
        let mut hints: HashMap<&str, Variant<'_>> = HashMap::new();
        hints.insert(
            "urgency",
            Variant::from(if note.urgent { 2_u8 } else { 1_u8 }),
        );
        hints.insert("desktop-entry", Variant::from("linuxhello-notify"));
        let actions: Vec<&str> = Vec::new();
        connection
            .call_method(
                Some("org.freedesktop.Notifications"),
                "/org/freedesktop/Notifications",
                Some("org.freedesktop.Notifications"),
                "Notify",
                &(
                    "Linux Hello",
                    0_u32,
                    "",
                    note.summary.as_str(),
                    body.as_str(),
                    actions,
                    hints,
                    -1_i32,
                ),
            )
            .await
            .is_ok()
    }
}

/// Whether the desktop's notification service shows a link in the text and opens it by itself
/// (`a_desktop_that_cannot_show_links_gets_the_text_alone`). Without an answer it does not.
async fn shows_links(connection: &Connection) -> bool {
    let answer = connection
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "GetCapabilities",
            &(),
        )
        .await;
    answer
        .and_then(|message| message.body().deserialize::<Vec<String>>())
        .is_ok_and(|names| names.iter().any(|name| name == SHOWS_LINKS))
}

impl Notifier for SessionNotifier {
    fn show(&mut self, note: &Note) -> bool {
        futures_lite::future::block_on(self.send(note))
    }
}

#[cfg(test)]
mod tests;
