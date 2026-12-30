//! The Agent client: one authentication from start to PAM code (ADR-0023, decisions 1 to 3 and the
//! amendments of 2026-11-19 and 2026-11-21).
//!
//! In plain words: when `sudo` or a login screen asks "is this the user?", this module opens a
//! *prompt* (the Agent's word for one attempt) for the user, asks the Agent to start the methods the
//! policy allows (fingerprint, face, PIN), and waits for the Agent's answer. When the PIN is one of
//! the methods it asks the person for the PIN through the PAM conversation (the question the
//! program running PAM shows), and sends the PIN to the Agent on the Agent's PIN socket, never on
//! the bus. When the person uses the sensor or the camera instead, they press Enter on an empty
//! PIN and the module waits for that method. The answer becomes a PAM code.
//!
//! KDE's lock screen asks two PAM services at the same time, and the module answers in both (ADR-0023,
//! amendment of 2026-12-28). Behind the password field (`context=unlock:pin`) it asks for the PIN. In
//! the service for a reader (`context=unlock:sensors`) it asks and says nothing and waits for a finger
//! or the face, which then opens the screen without Enter (`wait_for_a_sensor`).
//!
//! Fail closed for login, as ADR-0023 decision 2 defines it: whenever Linux Hello cannot give a
//! clear answer (the bus or the Agent is not there or hangs, the context is not named, the person
//! gives no answer in time) the module returns *unavailable*, so the PAM stack goes on to the
//! account password. It never returns success for that case (`pam_never_succeeds_when_agent_is_unreachable`,
//! property P-20). Every step has a deadline (`pam_returns_within_its_deadline_when_the_agent_hangs`).
//!
//! Only safe code is here; the PAM entry points that call it are in the crate's `entry` module.
//!
//! C4 component: `agentClient` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

mod bus;
pub mod wire;

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use linuxhello_dbus::status::{split_code, PIN_LOCKED, PIN_PAUSED};
use linuxhello_dbus::{
    is_password_word, PromptId, SignIn, SignInPart, AGENT_BUS_NAME, AGENT_INTERFACE,
    AGENT_OBJECT_PATH,
};
use zeroize::Zeroizing;

use bus::{Bus, BusError};
use wire::{Arg, Value};

/// The system bus socket. Never taken from the environment: `sudo` runs PAM with the invoking
/// user's environment, and a bus of the user's own could answer "success".
pub const SYSTEM_BUS: &str = "/run/dbus/system_bus_socket";

/// The Agent's PIN socket (`PIN_SOCKET` in the Agent's `main.rs`, ADR-0021).
pub const PIN_SOCKET: &str = "/run/linuxhello/pin.sock";

/// The reply byte of the PIN socket for an accepted PIN (`REPLY_ACCEPTED` of the Agent).
const REPLY_ACCEPTED: u8 = 0;

/// The line shown when Linux Hello cannot answer because the bus or the Agent failed, so that the
/// person knows the account password comes next (`an_unreachable_agent_is_announced`).
pub const UNAVAILABLE_LINE: &str = "Linux Hello is not available. Use your account password.";

/// The context of KDE's lock screen.
const LOCK_SCREEN: &str = "unlock";

/// What the PAM file `polkit-1` names for polkit's administrator window, KDE's "Authentication Required" (ADR-0027,
/// amendment of 2026-12-29, second part; #799). It is no context of the policy: the Agent applies the rules of
/// [`ADMIN_WINDOW_RULES`], and looks itself whether the person is at this machine, because polkit's helper may run in
/// no session (`the_admin_window_is_not_held_to_a_session_of_its_own`).
const ADMIN_WINDOW: &str = "admin-window";

/// The argument of `Authenticate` for [`ADMIN_WINDOW`], when the program that shows the window runs as `uid`; `None`
/// when it runs as somebody else, or nobody says who it is.
///
/// polkit's helper works for whoever asked, and a person may name any administrator to approve what they want. The
/// administrator's finger must not answer a window that somebody else sees, so the window is only for the person who
/// has it on their own screen. The helper talks to that program over its standard input, and the kernel says who is at
/// the other end; a helper that was started in another way has no such peer. The Agent then looks whether the
/// program is at this machine (`the_admin_window_is_only_for_the_person_who_sees_it`).
fn shown_to(uid: u32, input: impl std::os::fd::AsFd) -> Option<String> {
    let peer = rustix::net::sockopt::socket_peercred(input).ok()?;
    (peer.uid.as_raw() == uid).then(|| format!("{ADMIN_WINDOW}:{}", peer.pid.as_raw_nonzero()))
}

/// The policy context whose conditions hold for [`ADMIN_WINDOW`].
const ADMIN_WINDOW_RULES: &str = "sudo";

/// How many wrong PINs [`ADMIN_WINDOW`] takes before the attempt fails and the window starts anew. KDE shows only a
/// module's last message, and that of a new attempt replaces "Wrong PIN." at once, so the module asks again itself
/// (`a_wrong_pin_in_the_admin_window_is_said_with_the_next_question`).
const ADMIN_WINDOW_PINS: u32 = 3;

/// What the lock screen says after the word "password", which stays in its field.
const CLEAR_FIELD_LINE: &str = "Now clear the field, type your account password and press Enter.";

/// What the administrator window says when the Agent does not take part. It does so on purpose while it waits for the
/// account password itself, for example to reset a forgotten PIN, so "not available" would be wrong there
/// (`an_admin_window_the_agent_refuses_goes_on_to_the_password`).
const PASSWORD_HERE_LINE: &str = "Use your account password here, not your PIN.";

/// What the administrator window says after the word "password". It empties its field, but the last message stays,
/// and that one asks for the PIN (`the_admin_window_asks_for_the_password_after_the_word`).
const PASSWORD_NOW_LINE: &str = "Now type your account password and press Enter.";

/// What the person is told when the fingerprint reader the question named cannot be used any more and
/// the PIN still can: it was unplugged, or libfprint switched it off for a while to let it cool down
/// (#767).
const READER_GONE_LINE: &str = "The fingerprint sensor is not available now. Use your PIN.";

/// Said when the PIN was wrong.
const WRONG_PIN: &str = "Wrong PIN.";

/// Said while the Agent and the security chip check a typed PIN for longer than `Limits::unsaid` (#889). Without a
/// word a wait of some seconds, as after a longer pause of the computer, looks like a failure.
const CHECKING_LINE: &str = "Checking your PIN…";

/// Said while the camera looks for longer than `Limits::unsaid` after an empty answer (#889).
const CHECKING_FACE_LINE: &str = "Checking your face…";

/// What the module answers PAM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    /// The user is authenticated (`PAM_SUCCESS`).
    Success,
    /// The user was not authenticated: a wrong PIN, a finger or face that did not match, a lockout
    /// (`PAM_AUTH_ERR`).
    Denied,
    /// Linux Hello could not answer; the stack goes on to the password (`PAM_AUTHINFO_UNAVAIL`).
    Unavailable,
    /// No such user (`PAM_USER_UNKNOWN`).
    UserUnknown,
}

/// The deadlines of one authentication (ADR-0023, amendment of 2026-11-21, point 6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// To connect to the bus and finish `Hello`.
    pub connect: Duration,
    /// For each method call, and for the Agent's first report of the methods.
    pub call: Duration,
    /// For the answer after the PIN was sent, or when a sensor or camera is all that runs.
    pub wait: Duration,
    /// For a sensor or camera after an empty answer, before the PIN is asked for again.
    pub sensor: Duration,
    /// For a match that is already on its way after a second empty answer.
    pub settle: Duration,
    /// How long a check of a PIN or a face goes on before the person is told: a quick answer needs no word.
    pub unsaid: Duration,
    /// An empty answer that comes sooner than this after the second question was pressed before the
    /// question was there: nobody reads and answers that fast.
    pub reaction: Duration,
    /// For the whole authentication, whatever the person does.
    pub total: Duration,
}

impl Limits {
    /// The limits of ADR-0023: 250 ms, 2 s, 30 s, 120 s.
    pub const DEFAULT: Self = Self {
        connect: Duration::from_millis(250),
        call: Duration::from_secs(2),
        wait: Duration::from_secs(30),
        sensor: Duration::from_secs(3),
        settle: Duration::from_secs(1),
        unsaid: Duration::from_millis(500),
        reaction: Duration::from_millis(200),
        total: Duration::from_secs(120),
    };
}

/// The PAM conversation: how the module asks the person and tells them things.
pub trait Conversation {
    /// Asks `question` without echo; `None` when the application gives no answer (it was
    /// cancelled, or it cannot ask).
    fn secret(&mut self, question: &str) -> Option<Zeroizing<String>>;
    /// Gives `text` to the modules after this one as the account password.
    fn password(&mut self, text: &str);
    /// Shows `text` as information.
    fn info(&mut self, text: &str);
    /// Shows `text` as an error.
    fn error(&mut self, text: &str);
}

/// One authentication's inputs, as the PAM entry point read them.
pub struct Request<'a> {
    /// The value of the `context=` module argument, if there was one.
    pub context: Option<&'a str>,
    /// The PAM service (`sudo`, `sddm`, ...), for the prompt id.
    pub service: &'a str,
    /// The terminal or display, for the prompt id.
    pub terminal: &'a str,
    /// The machine the person signs in from (`PAM_RHOST`); empty for a session at this machine.
    pub remote_host: &'a str,
    /// The user being authenticated; `None` when the name is not a user.
    pub uid: Option<u32>,
}

/// Why a step failed: there is no clear answer, so the module answers unavailable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault;

impl From<BusError> for Fault {
    fn from(_: BusError) -> Self {
        Self
    }
}

/// What the Agent said about the prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signal {
    /// The methods running now (`ActiveMethods`).
    Active(Vec<String>),
    /// How the PIN ended (`MethodEnded`): outcome, seconds until another try. It never signs a person
    /// in; only [`Signal::Result`] does (ADR-0014, second amendment of 2026-11-22).
    PinEnded(String, u32),
    /// The fingerprint reader cannot be used any more (`MethodEnded`, outcome `unavailable`). It only
    /// decides whether the person is told so.
    ReaderGone,
    /// The outcome (`Result`): result, reason, seconds until another try.
    Result(String, String, u32),
    /// The prompt was closed (`Closed`).
    Closed,
    /// The Agent the prompt was opened with left the bus (`NameOwnerChanged` from the bus).
    AgentLeft,
}

/// The Agent as the flow uses it, so that the flow can be tested without a bus.
pub trait Agent {
    /// Calls `member` of the Agent's interface with `args`.
    ///
    /// # Errors
    ///
    /// [`Fault`] when the call fails or is refused.
    fn call(&mut self, member: &str, args: &[Arg<'_>]) -> Result<(), Fault>;
    /// The next signal about `prompt`; `None` when none came before `deadline`.
    ///
    /// # Errors
    ///
    /// [`Fault`] when the connection fails.
    fn signal(&mut self, prompt: &str, deadline: Instant) -> Result<Option<Signal>, Fault>;
    /// The next signal about `prompt` that has already come; `None` when there is none left. Asked
    /// after a question to the person, during which nobody listens to the Agent.
    ///
    /// # Errors
    ///
    /// [`Fault`] when the connection fails.
    fn waiting(&mut self, prompt: &str) -> Result<Option<Signal>, Fault>;
    /// The conditions of the prompt's user that may be shown at the prompt in `context`, each as
    /// code, severity and sentence (`GetPromptStatus`, ADR-0024 amendment of 2026-11-21).
    ///
    /// # Errors
    ///
    /// [`Fault`] when the call fails, is refused or the reply has another shape.
    fn conditions(
        &mut self,
        prompt: &str,
        context: &str,
    ) -> Result<Vec<(String, String, String)>, Fault>;
}

/// The PIN socket as the flow uses it.
pub trait PinPost {
    /// Sends `pin`; whether the Agent accepted it for checking (not whether it is right).
    ///
    /// # Errors
    ///
    /// [`Fault`] when it cannot be sent.
    fn send(&mut self, pin: &[u8]) -> Result<bool, Fault>;
}

/// How long a signal that has already come may take to be read. Not zero: a message that is cut off in
/// the middle makes the connection unusable.
const ALREADY_HERE: Duration = Duration::from_millis(20);

/// The Agent on the system bus.
struct BusAgent {
    /// The connection.
    bus: Bus,
    /// The unique name of the connection that owns the Agent's name; signals from anyone else are
    /// ignored.
    owner: String,
    /// The deadline of each call.
    call_limit: Duration,
}

impl BusAgent {
    /// Connects to the bus at `path` and finds the Agent's connection.
    fn connect(path: &Path, limits: &Limits) -> Result<Self, Fault> {
        let mut bus = Bus::connect(path, limits.connect)?;
        // Before the owner is looked up, so that a change after the lookup is never missed. A bus
        // that refuses the rule only costs the early end: the wait still has its deadlines.
        let _ = bus.watch_owner(AGENT_BUS_NAME, Instant::now() + limits.call);
        let reply = bus.call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetNameOwner",
            &[Arg::Str(AGENT_BUS_NAME)],
            Instant::now() + limits.call,
        )?;
        let Some(Value::Str(owner)) = reply.into_iter().next() else {
            return Err(Fault);
        };
        // From here on only the Agent's own signals are read at all (R-03, #346).
        bus.trust_signals_from(owner.clone());
        Ok(Self {
            bus,
            owner,
            call_limit: limits.call,
        })
    }
}

impl Agent for BusAgent {
    fn call(&mut self, member: &str, args: &[Arg<'_>]) -> Result<(), Fault> {
        self.bus.call(
            AGENT_BUS_NAME,
            AGENT_OBJECT_PATH,
            AGENT_INTERFACE,
            member,
            args,
            Instant::now() + self.call_limit,
        )?;
        Ok(())
    }

    fn conditions(
        &mut self,
        prompt: &str,
        context: &str,
    ) -> Result<Vec<(String, String, String)>, Fault> {
        let body = self.bus.call(
            AGENT_BUS_NAME,
            AGENT_OBJECT_PATH,
            AGENT_INTERFACE,
            "GetPromptStatus",
            &[Arg::Str(prompt), Arg::Str(context)],
            Instant::now() + self.call_limit,
        )?;
        match <[Value; 1]>::try_from(body) {
            Ok([Value::Triples(items)]) => Ok(items),
            _ => Err(Fault),
        }
    }

    fn waiting(&mut self, prompt: &str) -> Result<Option<Signal>, Fault> {
        self.signal(prompt, Instant::now() + ALREADY_HERE)
    }

    fn signal(&mut self, prompt: &str, deadline: Instant) -> Result<Option<Signal>, Fault> {
        loop {
            let Some(message) = self.bus.next_signal(deadline)? else {
                return Ok(None);
            };
            if message.sender.as_deref() == Some(bus::BUS_NAME) {
                // The Agent the prompt was opened with has left the bus (it stopped, crashed or is
                // restarting); a new Agent knows nothing of this prompt, so no answer will come.
                if let [Value::Str(name), Value::Str(old), Value::Str(_new)] =
                    message.body.as_slice()
                {
                    if name == AGENT_BUS_NAME && *old == self.owner {
                        return Ok(Some(Signal::AgentLeft));
                    }
                }
                continue;
            }
            if message.sender.as_deref() != Some(self.owner.as_str())
                || message.interface.as_deref() != Some(AGENT_INTERFACE)
            {
                continue;
            }
            if let Some(signal) = read_signal(message.member.as_deref(), &message.body, prompt) {
                return Ok(Some(signal));
            }
        }
    }
}

/// The signal of `member` with `body`, when it is about `prompt` and has the expected shape.
fn read_signal(member: Option<&str>, body: &[Value], prompt: &str) -> Option<Signal> {
    match (member?, body) {
        ("ActiveMethods", [Value::Str(id), Value::Strs(methods)]) if id == prompt => {
            Some(Signal::Active(methods.clone()))
        }
        ("Result", [Value::Str(id), Value::Str(result), Value::Str(reason), Value::U32(secs)])
            if id == prompt =>
        {
            Some(Signal::Result(result.clone(), reason.clone(), *secs))
        }
        (
            "MethodEnded",
            [Value::Str(id), Value::Str(method), Value::Str(outcome), Value::Str(_reason), Value::U32(secs)],
        ) if id == prompt => match (method.as_str(), outcome.as_str()) {
            ("pin", _) => Some(Signal::PinEnded(outcome.clone(), *secs)),
            ("fingerprint", "unavailable") => Some(Signal::ReaderGone),
            _ => None,
        },
        ("Closed", [Value::Str(id)]) if id == prompt => Some(Signal::Closed),
        _ => None,
    }
}

/// How long the module waits to connect to the Agent's PIN socket: as long as it waits to read or
/// write on it.
const PIN_CONNECT_LIMIT: Duration = Duration::from_secs(5);

/// The Agent's PIN socket at a path.
struct SocketPin<'a>(&'a Path);

impl PinPost for SocketPin<'_> {
    fn send(&mut self, pin: &[u8]) -> Result<bool, Fault> {
        let length = u16::try_from(pin.len()).map_err(|_| Fault)?;
        let mut stream =
            bus::connect_within(self.0, Instant::now() + PIN_CONNECT_LIMIT).map_err(|_| Fault)?;
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(|_| Fault)?;
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .map_err(|_| Fault)?;
        let mut frame = Zeroizing::new(length.to_be_bytes().to_vec());
        frame.extend_from_slice(pin);
        stream.write_all(&frame).map_err(|_| Fault)?;
        stream
            .shutdown(std::net::Shutdown::Write)
            .map_err(|_| Fault)?;
        let mut reply = [1_u8; 1];
        stream.read_exact(&mut reply).map_err(|_| Fault)?;
        Ok(reply[0] == REPLY_ACCEPTED)
    }
}

/// Whether `host`, the `PAM_RHOST` of a session, names this machine: nothing, or the loopback
/// address, as `sudo` and a display manager at this machine leave it. Anything else is a person at
/// another machine, for whom no sensor or camera here may answer (review finding R-04, #347).
pub fn is_local_host(host: &str) -> bool {
    matches!(host, "" | "localhost" | "127.0.0.1" | "::1")
}

/// Where the kernel names the logind session of this process (the audit session id), and where
/// systemd-logind keeps one small file per session, readable by everyone.
const SESSION_ID_FILE: &str = "/proc/self/sessionid";
/// The directory of those files.
const SESSIONS_DIR: &str = "/run/systemd/sessions";
/// The directory of logind's files about users, which name each user's graphical session.
const USERS_DIR: &str = "/run/systemd/users";
/// Where the kernel names the control group of this process, which systemd sets.
const CGROUP_FILE: &str = "/proc/self/cgroup";

/// The contexts in which the person may be anywhere: `sudo` runs inside whatever session the
/// program was started from, an SSH session included. At the login and lock screens the person is
/// at the machine by the nature of the service.
const NEEDS_LOCAL_SEAT: [&str; 2] = ["sudo", "session"];

/// Whether the process `session_id_file` belongs to is in a logind session that is at this machine:
/// a session of a seat, which is not remote, and in front. A session of nobody (a process outside
/// logind), a missing file and anything unreadable are "no": the answer is never a guess. The
/// facts are logind's, set by the service that made the session (sshd marks its sessions remote
/// through `PAM_RHOST`), and not by anything a program in the session can change, unlike its
/// environment (R-04, #347, `a_session_is_at_this_machine_only_when_logind_says_so`).
pub fn session_at_this_machine(session_id_file: &Path, sessions_dir: &Path) -> bool {
    let Ok(id) = std::fs::read_to_string(session_id_file) else {
        return false;
    };
    let id = id.trim();
    // 4294967295 is "no session".
    id != "4294967295" && named_session_is_here(id, sessions_dir)
}

/// Whether the logind session `id` has a seat, is not remote and is in front.
fn named_session_is_here(id: &str, sessions_dir: &Path) -> bool {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(sessions_dir.join(id)) else {
        return false;
    };
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
    };
    value("REMOTE") == Some("0")
        && value("ACTIVE") == Some("1")
        && value("SEAT").is_some_and(|seat| !seat.is_empty())
}

/// The user whose service manager (`systemd --user`) started this process, read from the text of
/// `/proc/self/cgroup`; `None` for a process that was started in any other way.
fn service_manager_user(cgroup: &str) -> Option<&str> {
    let path = cgroup.lines().find_map(|line| line.strip_prefix("0::"))?;
    let (uid, rest) = path
        .strip_prefix("/user.slice/user-")?
        .split_once(".slice/user@")?;
    let (manager, _) = rest.split_once(".service/")?;
    (manager == uid && !uid.is_empty() && uid.bytes().all(|b| b.is_ascii_digit())).then_some(uid)
}

/// Whether this process runs under its user's service manager while that user's graphical session is
/// at this machine and in front. Plasma starts every program of its menu this way, a terminal
/// included, so `sudo` there is in no session of its own (#749).
///
/// This does not show that the person is here: a shell over SSH can start a program under the same
/// manager. It is enough to ask the Agent, which makes its own check before it starts a sensor (P-48);
/// the PIN may be typed from anywhere (ADR-0023).
pub fn managed_beside_a_local_session(
    cgroup_file: &Path,
    users_dir: &Path,
    sessions_dir: &Path,
) -> bool {
    let Ok(cgroup) = std::fs::read_to_string(cgroup_file) else {
        return false;
    };
    let Some(uid) = service_manager_user(&cgroup) else {
        return false;
    };
    let Ok(user) = std::fs::read_to_string(users_dir.join(uid)) else {
        return false;
    };
    user.lines()
        .find_map(|line| line.strip_prefix("DISPLAY="))
        .is_some_and(|id| named_session_is_here(id, sessions_dir))
}

/// What the PAM file asks for with `argument`: as [`SignIn::parse`] reads it, or the whole sign-in of
/// [`ADMIN_WINDOW`]; `None` for anything else.
fn sign_in(argument: &str) -> Option<SignIn<'_>> {
    // What the PAM file names, or that with the process that `shown_to` adds.
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let rest = argument.strip_prefix(ADMIN_WINDOW);
    if rest.is_some_and(|rest| rest.is_empty() || rest.strip_prefix(':').is_some_and(digits)) {
        return Some(SignIn {
            context: ADMIN_WINDOW,
            part: SignInPart::Whole,
        });
    }
    SignIn::parse(argument)
}

/// Whether `context` is held to a logind session of this process at this machine ([`NEEDS_LOCAL_SEAT`]).
fn needs_local_seat(context: Option<&str>) -> bool {
    context.is_some_and(|context| NEEDS_LOCAL_SEAT.contains(&context))
}

/// Authenticates `request` against the Agent on the system bus, asking through `conversation`.
/// For `sudo` and `session` the process must be in a logind session at this machine
/// ([`session_at_this_machine`]) or beside one ([`managed_beside_a_local_session`]); otherwise nothing is asked of the Agent and the answer is
/// "unavailable", so that a shell reached over SSH asks for the password.
pub fn authenticate(request: &Request<'_>, conversation: &mut dyn Conversation) -> Code {
    if needs_local_seat(request.context)
        && !session_at_this_machine(Path::new(SESSION_ID_FILE), Path::new(SESSIONS_DIR))
        && !managed_beside_a_local_session(
            Path::new(CGROUP_FILE),
            Path::new(USERS_DIR),
            Path::new(SESSIONS_DIR),
        )
    {
        return Code::Unavailable;
    }
    authenticate_at(
        Path::new(SYSTEM_BUS),
        Path::new(PIN_SOCKET),
        &Limits::DEFAULT,
        request,
        conversation,
    )
}

/// [`authenticate`] with the bus, the PIN socket and the limits given, for tests.
pub fn authenticate_at(
    bus: &Path,
    pin_socket: &Path,
    limits: &Limits,
    request: &Request<'_>,
    conversation: &mut dyn Conversation,
) -> Code {
    let start = Instant::now();
    let Some((argument, asked)) = request
        .context
        .and_then(|argument| Some((argument, sign_in(argument)?)))
    else {
        return Code::Unavailable;
    };
    // A name that is no user is "unavailable", not "unknown": `PAM_USER_UNKNOWN` ends the stack under
    // `default=die` without a password prompt, which would tell an observer at the console which
    // names exist; "unavailable" lets `pam_unix` ask for a password for every name alike (#359).
    let Some(uid) = request.uid else {
        return Code::Unavailable;
    };
    // A person at another machine (sudo inside an SSH session) is not at the sensor or the camera
    // here: the fingerprint of whoever sits at this machine must not answer for them. Nothing is
    // asked of the Agent, and the stack goes on to the password (`a_remote_session_never_reaches_the_agent`).
    if !is_local_host(request.remote_host) {
        return Code::Unavailable;
    }
    let shown = if asked.context == ADMIN_WINDOW {
        // Somebody else's window: the stack goes on to the password, which that person has to know.
        let Some(shown) = shown_to(uid, std::io::stdin()) else {
            conversation.info(PASSWORD_HERE_LINE);
            return Code::Unavailable;
        };
        Some(shown)
    } else {
        None
    };
    let argument = shown.as_deref().unwrap_or(argument);
    let Ok(mut agent) = BusAgent::connect(bus, limits) else {
        if asked.part != SignInPart::Sensors {
            conversation.info(UNAVAILABLE_LINE);
        }
        return Code::Unavailable;
    };
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let session = format!("{}-{nanos}", std::process::id());
    let prompt = PromptId::derive(request.service, request.terminal, &session);
    run(
        &mut agent,
        &mut SocketPin(pin_socket),
        conversation,
        prompt.as_str(),
        uid,
        argument,
        limits,
        start,
    )
}

/// Waits for a finger or the face in the lock screen's service for a reader, without a question and
/// without a message (`a_finger_in_the_sensor_service_opens_without_a_question`; ADR-0023, amendment of
/// 2026-12-28).
///
/// The Agent lets a finger that missed touch again. KDE cannot stop a service that asks nothing, so
/// the wait ends after `limits.total`, and the prompt is closed so that the reader is free
/// (`the_sensor_service_gives_the_reader_back_after_two_minutes`). KDE leaves a service that answered
/// "unavailable" out until the next lock, so that is the answer only when nothing could run
/// (`time_that_ran_out_is_not_unavailable`). When everything that ran has ended, such as a camera that
/// found nobody, the answer waits for the same end: newer versions of KDE start the service again at
/// once, and the camera would never rest
/// (`a_sensor_service_whose_methods_have_all_ended_waits_and_is_denied`).
fn wait_for_a_sensor(
    agent: &mut dyn Agent,
    prompt: &str,
    uid: u32,
    argument: &str,
    limits: &Limits,
    start: Instant,
) -> Code {
    let end = start + limits.total;
    if agent
        .call("OpenPrompt", &[Arg::Str(prompt), Arg::I64(i64::from(uid))])
        .is_err()
    {
        return Code::Unavailable;
    }
    let code = sensor_answer(agent, prompt, argument, end).unwrap_or(Code::Unavailable);
    let _ = agent.call("ClosePrompt", &[Arg::Str(prompt)]);
    if code == Code::Denied {
        std::thread::sleep(end.saturating_duration_since(Instant::now()));
    }
    code
}

/// What the Agent says about the finger and the face until `end`.
fn sensor_answer(
    agent: &mut dyn Agent,
    prompt: &str,
    argument: &str,
    end: Instant,
) -> Result<Code, Fault> {
    agent.call("Subscribe", &[Arg::Str(prompt)])?;
    agent.call("Authenticate", &[Arg::Str(prompt), Arg::Str(argument)])?;
    let mut ran = false;
    while let Some(signal) = agent.signal(prompt, end)? {
        match signal {
            Signal::Active(methods) => ran |= !methods.is_empty(),
            Signal::Result(result, ..) if result == "success" => return Ok(Code::Success),
            Signal::Result(..) | Signal::Closed if ran => return Ok(Code::Denied),
            Signal::Result(..) | Signal::Closed | Signal::AgentLeft => {
                return Ok(Code::Unavailable)
            }
            Signal::PinEnded(..) | Signal::ReaderGone => {}
        }
    }
    Ok(Code::Denied)
}

/// The flow on an `agent`: open the prompt, start, ask, wait, close. The prompt is always closed
/// once it was opened (`the_prompt_is_always_closed`). When a call to the Agent or the bus fails
/// the person is told that Linux Hello is not available (`an_unreachable_agent_is_announced`);
/// an answer of *unavailable* the person chose (an empty PIN) or a timeout is not announced.
///
/// `argument` is what the PAM file names: a context, and for the lock screen a part of it ([`SignIn`]), or
/// `admin-window`.
#[allow(clippy::too_many_arguments)]
pub fn run(
    agent: &mut dyn Agent,
    pins: &mut dyn PinPost,
    conversation: &mut dyn Conversation,
    prompt: &str,
    uid: u32,
    argument: &str,
    limits: &Limits,
    start: Instant,
) -> Code {
    let Some(SignIn { context, part }) = sign_in(argument) else {
        return Code::Unavailable;
    };
    if part == SignInPart::Sensors {
        return wait_for_a_sensor(agent, prompt, uid, argument, limits, start);
    }
    let mut start = start;
    let mut prompt = prompt.to_string();
    let mut told = Vec::new();
    let mut answer = None;
    let mut wrong = 0;
    // Every round after the first takes an answer of the person, at most one PIN and one empty
    // answer, or follows one of at most `ADMIN_WINDOW_PINS` wrong PINs, so this ends
    // (`two_empty_answers_give_the_password_across_attempts`, `a_wrong_pin_in_the_admin_window_is_refused`).
    loop {
        if agent
            .call("OpenPrompt", &[Arg::Str(&prompt), Arg::I64(i64::from(uid))])
            .is_err()
        {
            conversation.info(UNAVAILABLE_LINE);
            // As below: a wrong PIN never leads on to the password (P-32).
            return if wrong > 0 {
                Code::Denied
            } else {
                Code::Unavailable
            };
        }
        let locked = tell(agent, conversation, &prompt, context, &mut told);
        if locked.is_some() && matches!(answer, Some(Answer::Pin(_))) {
            // Typed as a PIN for an earlier attempt: of no use now, and never tried as a password.
            answer = None;
        }
        let mut to_password = false;
        let attempt = Attempt {
            wrong_before: wrong > 0,
            to_password: &mut to_password,
            agent: &mut *agent,
            pins: &mut *pins,
            conversation: &mut *conversation,
            prompt: &prompt,
            context,
            argument,
            beside_sensors: part == SignInPart::Pin,
            limits,
            end: start + limits.total,
            came: VecDeque::new(),
            locked,
        };
        let ended = attempt
            .steps(context, answer.take())
            .unwrap_or_else(|Fault| {
                conversation.info(UNAVAILABLE_LINE);
                Ended::With(Code::Unavailable)
            });
        if matches!(ended, Ended::With(Code::Success)) {
            tell(agent, conversation, &prompt, context, &mut told);
        }
        let _ = agent.call("ClosePrompt", &[Arg::Str(&prompt)]);
        match ended {
            // After a wrong PIN only the person's own choice or a lock leads on to the password (P-32).
            Ended::With(Code::Unavailable) if wrong > 0 && !to_password => return Code::Denied,
            Ended::With(code) => return code,
            Ended::WrongPin => {
                wrong += 1;
                if context != ADMIN_WINDOW || wrong == ADMIN_WINDOW_PINS {
                    return Code::Denied;
                }
                prompt = PromptId::derive("another-pin", context, &prompt)
                    .as_str()
                    .to_string();
                start = Instant::now();
            }
            Ended::Late(late) => {
                // An id of its own, so that a late signal of the old prompt is not taken for one of the
                // new (`signals_of_the_old_prompt_do_not_reach_the_new_attempt`).
                prompt = PromptId::derive("late-answer", context, &prompt)
                    .as_str()
                    .to_string();
                answer = Some(late);
                start = Instant::now();
            }
        }
    }
}

/// The most conditions shown at one prompt; the Agent's closed set of codes is smaller.
const MAX_CONDITIONS: usize = 8;

/// Shows the Agent's conditions for the prompt's user as PAM messages, an error for `severe` and
/// a text otherwise, each code once (`told` holds those already shown). A locked or paused PIN is not shown but
/// returned, as its sentence: what the person can do instead depends on the methods that run. A call
/// that fails is ignored: the status never changes the answer and never asks anything
/// (`the_conditions_are_shown_as_pam_messages`, `a_failed_status_call_changes_nothing`).
fn tell(
    agent: &mut dyn Agent,
    conversation: &mut dyn Conversation,
    prompt: &str,
    context: &str,
    told: &mut Vec<String>,
) -> Option<String> {
    let rules = if context == ADMIN_WINDOW {
        ADMIN_WINDOW_RULES
    } else {
        context
    };
    let conditions = agent.conditions(prompt, rules).ok()?;
    let mut pin_locked = None;
    for (code, severity, sentence) in conditions {
        if told.len() >= MAX_CONDITIONS {
            return pin_locked;
        }
        // A PIN paused for everybody is as much out of use as the person's own lock (P-36).
        if [PIN_LOCKED, PIN_PAUSED].contains(&split_code(&code).0) {
            // With both the person reads about the pause, which the Agent names last.
            pin_locked = Some(sentence);
            continue;
        }
        if told.contains(&code) {
            continue;
        }
        if severity == "severe" {
            conversation.error(&sentence);
        } else {
            conversation.info(&sentence);
        }
        told.push(code);
    }
    pin_locked
}

/// The question for the PIN when `methods` run (ADR-0023, amendment of 2026-11-21, point 3). After an
/// `empty` answer the next empty one leads to the account password, and the question says so: nobody
/// guesses it (`the_second_question_says_how_to_use_the_password`, #774). Not where the camera runs:
/// the greeter offers another look only while the question names the camera.
fn question(methods: &[String], empty: bool) -> &'static str {
    if empty && !methods.iter().any(|m| m == "face") {
        return "PIN (or press Enter again to use your password): ";
    }
    let finger = methods.iter().any(|m| m == "fingerprint");
    let face = methods.iter().any(|m| m == "face");
    match (finger, face) {
        (true, true) => {
            "PIN (or use the fingerprint sensor or the camera, then press Enter). To use your password, type \"password\": "
        },
        (true, false) => {
            "PIN (or touch the fingerprint sensor and press Enter). To use your password, type \"password\": "
        },
        (false, true) => {
            "PIN (or look at the camera and press Enter). To use your password, type \"password\": "
        },
        (false, false) => "PIN (to use your password, type \"password\"): ",
    }
}

/// The question while the PIN is locked and `methods` can still sign the person in. What is typed is
/// the account password (`a_locked_pin_still_takes_a_finger_and_what_is_typed_is_the_password`, #825).
fn locked_question(methods: &[String]) -> &'static str {
    let finger = methods.iter().any(|m| m == "fingerprint");
    let face = methods.iter().any(|m| m == "face");
    match (finger, face) {
        (true, true) => {
            "Account password (or use the fingerprint sensor or the camera, then press Enter): "
        }
        (true, false) => "Account password (or touch the fingerprint sensor and press Enter): ",
        _ => "Account password (or look at the camera and press Enter): ",
    }
}

/// What a person can do while the PIN is locked and `methods` run, after the sentence that says so.
fn locked_line(methods: &[String]) -> &'static str {
    let finger = methods.iter().any(|m| m == "fingerprint");
    let face = methods.iter().any(|m| m == "face");
    match (finger, face) {
        (true, true) => "Type your account password, or use the fingerprint sensor or the camera, and press Enter.",
        (true, false) => "Type your account password, or touch the fingerprint sensor, and press Enter.",
        (false, true) => "Type your account password, or look at the camera, and press Enter.",
        (false, false) => "Use your account password.",
    }
}

/// What a window of KDE takes while `methods` run, as a message: the lock screen and the administrator window show a
/// module's messages, and their field always says "Password", whatever the module asks
/// (`the_lock_screen_is_told_in_a_message_what_it_takes`, #805;
/// `the_admin_window_is_told_in_a_message_what_it_takes`, #799).
fn field_line(methods: &[String]) -> &'static str {
    let finger = methods.iter().any(|m| m == "fingerprint");
    let face = methods.iter().any(|m| m == "face");
    match (finger, face) {
        (true, true) => "Type your PIN, or use the fingerprint sensor or the camera, and press Enter. To use your password instead, type: password",
        (true, false) => "Type your PIN, or touch the fingerprint sensor, and press Enter. To use your password instead, type: password",
        (false, true) => "Type your PIN, or look at the camera, and press Enter. To use your password instead, type: password",
        (false, false) => "Type your PIN and press Enter. To use your password instead, type: password",
    }
}

/// What the person is told to do when `methods` run without the PIN
/// (`both_sensor_and_camera_are_named`).
fn announcement(methods: &[String]) -> &'static str {
    let finger = methods.iter().any(|m| m == "fingerprint");
    let face = methods.iter().any(|m| m == "face");
    match (finger, face) {
        (true, true) => "Touch the fingerprint sensor or look at the camera.",
        (true, false) => "Touch the fingerprint sensor.",
        _ => "Look at the camera.",
    }
}

/// What the person answered to a question.
enum Answer {
    /// This PIN.
    Pin(Zeroizing<String>),
    /// Enter on an empty line.
    Empty,
}

/// How an attempt ended.
enum Ended {
    /// With this code.
    With(Code),
    /// With a wrong PIN, which the person was told.
    WrongPin,
    /// Before the person answered: the answer is for a new attempt.
    Late(Answer),
}

/// What came of a question for the PIN.
enum Asked {
    /// The PIN was sent to the Agent.
    Sent,
    /// The person pressed Enter on an empty line.
    Empty,
    /// The Agent said something while the question was open that leaves no use for the PIN. It is
    /// wiped, and what the Agent said comes next.
    NoUse,
    /// The attempt is over.
    Over(Ended),
}

/// One attempt: the steps between opening and closing a prompt.
struct Attempt<'a> {
    /// Whether the PIN before this attempt was wrong.
    wrong_before: bool,
    /// Set when the person chose the account password, or no PIN is of use.
    to_password: &'a mut bool,
    /// The Agent.
    agent: &'a mut dyn Agent,
    /// Its PIN socket.
    pins: &'a mut dyn PinPost,
    /// The person.
    conversation: &'a mut dyn Conversation,
    /// The prompt's id.
    prompt: &'a str,
    /// What the person signs in to.
    context: &'a str,
    /// The same as the Agent is told it, with the part of the sign-in where there is one.
    argument: &'a str,
    /// Whether the finger and the face are asked for in another service at the same time.
    beside_sensors: bool,
    /// The limits.
    limits: &'a Limits,
    /// When the attempt must be over.
    end: Instant,
    /// What the Agent said while a question was open, not looked at yet.
    came: VecDeque<Signal>,
    /// The sentence that says the PIN is locked, when it is: then no PIN is asked for or sent.
    locked: Option<String>,
}

impl Attempt<'_> {
    /// The end of a wait of `limit` that begins now, never after the end of the attempt.
    fn soon(&self, limit: Duration) -> Instant {
        (Instant::now() + limit).min(self.end)
    }

    /// The next signal: first what came while a question was open.
    fn next(&mut self, until: Instant) -> Result<Option<Signal>, Fault> {
        match self.came.pop_front() {
            Some(signal) => Ok(Some(signal)),
            None => self.agent.signal(self.prompt, until),
        }
    }

    /// Reads what the Agent said while a question was open. `true` when the attempt has ended because
    /// its time ran out or its prompt was closed. When something else has decided it, only that is
    /// kept: the methods that ran before it are of no use any more.
    fn catch_up(&mut self) -> Result<bool, Fault> {
        while let Some(signal) = self.agent.waiting(self.prompt)? {
            match &signal {
                Signal::Closed => return Ok(true),
                Signal::Result(result, reason, _) if result == "failure" && reason == "timeout" => {
                    return Ok(true)
                }
                Signal::Result(..) | Signal::AgentLeft => {
                    self.came = [signal].into();
                    return Ok(false);
                }
                Signal::Active(_) | Signal::PinEnded(..) | Signal::ReaderGone => {
                    self.came.push_back(signal);
                }
            }
        }
        Ok(false)
    }

    /// Whether what came while the question was open still lets the Agent check a PIN.
    fn takes_a_pin(&self) -> bool {
        match self.came.back() {
            Some(Signal::Result(..) | Signal::AgentLeft) => false,
            _ => self
                .came
                .iter()
                .rev()
                .find_map(|signal| match signal {
                    Signal::Active(methods) => Some(methods.iter().any(|m| m == "pin")),
                    _ => None,
                })
                .unwrap_or(true),
        }
    }

    /// Asks for the PIN while `methods` run and sends it to the Agent. The question stays open as long
    /// as the person likes, and KDE's lock screen opens it when the screen wakes; the Agent gives up
    /// after a minute. An answer that comes later goes to a new attempt, but a second empty one (after
    /// `empty` earlier ones) does not: it means the password (#758; ADR-0023, amendment of 2026-12-26,
    /// second part).
    fn ask(&mut self, methods: &[String], empty: u32) -> Result<Asked, Fault> {
        let asked = if self.locked.is_some() {
            locked_question(methods)
        } else {
            question(methods, empty > 0)
        };
        let Some(pin) = self.conversation.secret(asked) else {
            return Ok(Asked::Over(Ended::With(Code::Unavailable)));
        };
        *self.to_password = pin.is_empty() || is_password_word(&pin) || self.locked.is_some();
        // Never sent and never counted as a PIN
        // (`the_word_password_switches_to_the_password_and_is_not_sent_as_a_pin`, #805).
        if is_password_word(&pin) {
            match self.context {
                LOCK_SCREEN => self.conversation.info(CLEAR_FIELD_LINE),
                ADMIN_WINDOW => self.conversation.info(PASSWORD_NOW_LINE),
                _ => {}
            }
            return Ok(Asked::Over(Ended::With(Code::Unavailable)));
        }
        if self.locked.is_some() && !pin.is_empty() {
            return Ok(self.hand_over(&pin));
        }
        let ended = self.catch_up()?;
        if pin.is_empty() {
            return Ok(if ended && empty == 0 {
                Asked::Over(Ended::Late(Answer::Empty))
            } else if ended {
                Asked::Over(Ended::With(Code::Unavailable))
            } else {
                Asked::Empty
            });
        }
        if ended {
            return Ok(Asked::Over(Ended::Late(Answer::Pin(pin))));
        }
        if !self.takes_a_pin() {
            return Ok(Asked::NoUse);
        }
        self.send(&pin)
    }

    /// Gives what was typed while the PIN is locked to the next module as the account password. The
    /// Agent never sees it. A finger that matched meanwhile signs the person in instead.
    fn hand_over(&mut self, typed: &str) -> Asked {
        if matches!(self.catch_up(), Ok(false))
            && matches!(self.came.back(), Some(Signal::Result(result, ..)) if result == "success")
        {
            return Asked::NoUse;
        }
        self.conversation.password(typed);
        Asked::Over(Ended::With(Code::Unavailable))
    }

    /// Says that the PIN is locked and what is left, and leaves the rest to the password.
    fn only_the_password(&mut self) -> Ended {
        if let Some(sentence) = &self.locked {
            *self.to_password = true;
            self.conversation
                .info(&format!("{sentence} {}", locked_line(&[])));
        }
        Ended::With(Code::Unavailable)
    }

    /// Sends `pin` to the Agent. It is called at most once for a PIN, and never again after a failure:
    /// the module cannot tell what became of it (`a_pin_is_never_sent_to_two_attempts`).
    fn send(&mut self, pin: &str) -> Result<Asked, Fault> {
        if Instant::now() + self.limits.wait > self.end {
            // Too little of the total is left to read the answer: a PIN sent now would be used up and
            // counted, and the module would then answer "unavailable" and the password prompt would
            // follow (R-16, #358).
            return Ok(Asked::Over(Ended::With(Code::Unavailable)));
        }
        self.agent.call("ExpectPin", &[Arg::Str(self.prompt)])?;
        if !self.pins.send(pin.as_bytes())? {
            return Ok(Asked::Over(Ended::With(Code::Unavailable)));
        }
        Ok(Asked::Sent)
    }

    /// Tells the person that the PIN was wrong.
    fn refused(&mut self) -> Ended {
        self.conversation.error(WRONG_PIN);
        Ended::WrongPin
    }

    /// Runs the attempt, with the person's `answer` when an earlier attempt ended before it came.
    ///
    /// An empty answer means "I use the sensor". The module then looks at the sensor for
    /// `limits.sensor` and asks again, because a lock screen shows its field all the time and throws
    /// away what is typed while no question is open; a second empty answer gives the password. A wrong
    /// PIN ends the attempt at once for the same reason (ADR-0023, amendment of 2026-12-26; #755).
    fn steps(mut self, context: &str, answer: Option<Answer>) -> Result<Ended, Fault> {
        let mut answer = answer;
        self.agent.call("Subscribe", &[Arg::Str(self.prompt)])?;
        let started = self.agent.call(
            "Authenticate",
            &[Arg::Str(self.prompt), Arg::Str(self.argument)],
        );
        if started.is_err() && context == ADMIN_WINDOW {
            self.conversation.info(PASSWORD_HERE_LINE);
            return Ok(Ended::With(Code::Unavailable));
        }
        started?;
        let mut until = self.soon(self.limits.call);
        let mut answered: Option<Vec<String>> = None;
        let mut pin_sent = false;
        // The Agent said that the PIN was right. Another factor may still be missing, so this ends
        // nothing; it only says that `pin` leaving the running methods is no refusal.
        let mut pin_matched = false;
        // How often the person pressed Enter on an empty line, in an earlier attempt too.
        let mut empty = 0;
        // The PIN was sent and the Agent then dropped it from the running methods: it was wrong. From
        // then on nothing may end in the password, not even a reader that never answers
        // (`a_wrong_pin_then_a_silent_reader_never_falls_through_to_the_password`, P-32).
        let mut pin_refused = false;
        // The reader that an earlier question named is gone, and the person does not know it yet.
        let mut reader_gone = false;
        // When to say that the PIN or the face is being checked, and the line that says it, until it was said or
        // the check is over.
        let mut say_checking: Option<(Instant, &str)> = None;
        loop {
            let heard = match self.next(say_checking.map_or(until, |(say, _)| say.min(until))) {
                Ok(heard) => heard,
                // Once a PIN was refused, nothing that goes wrong afterwards may turn that into
                // "unavailable", which would go on to the password prompt (P-32, review finding R-03,
                // #346).
                Err(Fault) if pin_refused => return Ok(self.refused()),
                Err(fault) => return Err(fault),
            };
            if let Some((say, line)) = say_checking {
                // Only a wait that is really that long: nothing was heard, and the time has come
                // (`a_long_check_of_the_pin_is_said_once_and_a_quick_one_is_not`,
                // `a_long_look_of_the_camera_is_said_once_and_a_quick_one_is_not`).
                if heard.is_none() && Instant::now() >= say && say < until {
                    say_checking = None;
                    self.conversation.info(line);
                    continue;
                }
                let over = match &heard {
                    // The Agent has answered about the PIN, or the whole wait is over.
                    None | Some(Signal::PinEnded(..)) => true,
                    // The camera has given up (`a_camera_that_has_given_up_is_not_said_to_check`).
                    Some(Signal::Active(methods)) => {
                        line == CHECKING_FACE_LINE && !methods.iter().any(|m| m == "face")
                    }
                    Some(_) => false,
                };
                if over {
                    say_checking = None;
                }
            }
            let Some(signal) = heard else {
                if pin_refused {
                    return Ok(self.refused());
                }
                let methods = answered.clone().unwrap_or_default();
                if empty != 1 || pin_sent || !methods.iter().any(|m| m == "pin") {
                    return Ok(Ended::With(Code::Unavailable));
                }
                if std::mem::take(&mut reader_gone) {
                    self.conversation.info(READER_GONE_LINE);
                }
                let asked_at = Instant::now();
                let mut asked = self.ask(&methods, empty)?;
                // KDE's lock screen keeps an Enter that is pressed while no question is open and gives
                // it to the next one. Somebody who typed the PIN during the wait would land at the
                // password (`an_enter_pressed_before_the_second_question_does_not_answer_it`).
                if matches!(asked, Asked::Empty) && asked_at.elapsed() < self.limits.reaction {
                    asked = self.ask(&methods, empty)?;
                }
                match asked {
                    Asked::Sent => {
                        pin_sent = true;
                        say_checking = Some((self.soon(self.limits.unsaid), CHECKING_LINE));
                        until = self.soon(self.limits.wait);
                    }
                    // A match may have come while the question was open, or be on its way.
                    Asked::Empty => {
                        empty = 2;
                        until = self.soon(self.limits.settle);
                    }
                    Asked::NoUse => until = self.soon(self.limits.wait),
                    Asked::Over(ended) => return Ok(ended),
                }
                continue;
            };
            match signal {
                // A result before any method ran means none could (no PIN set, no finger enrolled, an
                // unsatisfiable context): not a refusal of the person, so the password
                // (`no_method_that_can_run_is_unavailable_not_denied`).
                Signal::Result(result, _, _) if answered.is_none() && result != "success" => {
                    return Ok(self.only_the_password())
                }
                Signal::Result(result, reason, _)
                    if pin_refused && result == "failure" && reason == "timeout" =>
                {
                    return Ok(self.refused())
                }
                Signal::Result(result, reason, seconds) => {
                    *self.to_password |= result == "locked-out";
                    let code = outcome(
                        &result,
                        &reason,
                        seconds,
                        pin_sent,
                        context,
                        self.conversation,
                    );
                    return Ok(if pin_sent && code == Code::Denied {
                        Ended::WrongPin
                    } else {
                        Ended::With(code)
                    });
                }
                Signal::PinEnded(how, _) if pin_sent && how == "matched" => pin_matched = true,
                Signal::PinEnded(how, seconds) if pin_sent && how == "locked-out" => {
                    *self.to_password = true;
                    return Ok(Ended::With(outcome(
                        "locked-out",
                        "",
                        seconds,
                        true,
                        context,
                        self.conversation,
                    )));
                }
                Signal::PinEnded(..) if pin_sent => return Ok(self.refused()),
                Signal::PinEnded(..) => {}
                // Only a reader that a question or an announcement named is worth a word
                // (`a_reader_the_question_never_named_is_not_mentioned`).
                Signal::ReaderGone => {
                    reader_gone = answered
                        .as_ref()
                        .is_some_and(|named| named.iter().any(|m| m == "fingerprint"));
                }
                Signal::Closed | Signal::AgentLeft if pin_refused => return Ok(self.refused()),
                Signal::Closed => return Ok(Ended::With(Code::Unavailable)),
                // ADR-0023: when the Agent is not there the module answers unavailable, so that the
                // stack goes on to the account password (`the_agent_leaving_mid_attempt_is_unavailable`).
                Signal::AgentLeft => {
                    self.conversation.info(UNAVAILABLE_LINE);
                    return Ok(Ended::With(Code::Unavailable));
                }
                Signal::Active(methods) => {
                    let pin_runs = methods.iter().any(|m| m == "pin");
                    if pin_sent && !pin_matched && !pin_runs {
                        pin_refused = true;
                    }
                    if methods.is_empty() || answered.as_ref() == Some(&methods) {
                        continue;
                    }
                    let first = answered.is_none();
                    answered = Some(methods.clone());
                    let other = methods.iter().any(|m| m == "fingerprint" || m == "face");
                    if let Some(sentence) = self.locked.clone() {
                        // No PIN is of use, and nothing else can sign the person in (any more).
                        if !other {
                            return Ok(self.only_the_password());
                        }
                        if first && empty == 0 && answer.is_none() {
                            self.conversation
                                .info(&format!("{sentence} {}", locked_line(&methods)));
                        }
                    }
                    if empty > 0 && pin_runs && other && !pin_sent && answer.is_none() {
                        // The person pressed Enter and the camera or the reader has given up meanwhile, while
                        // the other one goes on. That is no reason for another question: it would take
                        // the account password for a PIN, and the count of empty answers would start again
                        // (`two_empty_answers_give_the_password_also_when_the_camera_gives_up_in_between`).
                        continue;
                    }
                    if pin_sent && pin_runs {
                        // The Agent is still checking the PIN that was typed, and another method ended
                        // meanwhile. Asking again would let the next answer decide the attempt and
                        // throw that PIN away; one PIN per attempt (ADR-0023, amendment of 2026-11-21)
                        // (`a_method_that_ends_while_the_pin_is_checked_does_not_ask_again`, #441).
                    } else if pin_runs {
                        // A question cannot be taken back, so this is the first moment to say it
                        // (`a_reader_that_goes_away_is_said_once_before_the_pin_question`).
                        if std::mem::take(&mut reader_gone) {
                            self.conversation.info(READER_GONE_LINE);
                        }
                        // The answer that came too late for the earlier attempt, or a new one.
                        let asked = match answer.take() {
                            Some(Answer::Pin(pin)) => self.send(&pin)?,
                            Some(Answer::Empty) => Asked::Empty,
                            None => {
                                if [LOCK_SCREEN, ADMIN_WINDOW].contains(&context)
                                    && empty == 0
                                    && self.locked.is_none()
                                {
                                    let line = field_line(&methods);
                                    if self.wrong_before {
                                        self.conversation.info(&format!("{WRONG_PIN} {line}"));
                                    } else {
                                        self.conversation.info(line);
                                    }
                                }
                                self.ask(&methods, empty)?
                            }
                        };
                        match asked {
                            Asked::Sent => {
                                pin_sent = true;
                                say_checking = Some((self.soon(self.limits.unsaid), CHECKING_LINE));
                            }
                            // The sensors answer in the other service. People press Enter after a
                            // touch from habit, so the first empty answer only asks again
                            // (`an_empty_answer_beside_the_sensor_service_asks_again_at_once`).
                            Asked::Empty if !other && self.beside_sensors && empty == 0 => {
                                empty = 1;
                                until = self.soon(ALREADY_HERE);
                                continue;
                            }
                            // Only the PIN can be used and the person gave none: they want the
                            // password.
                            Asked::Empty if !other => return Ok(Ended::With(Code::Unavailable)),
                            Asked::Empty => {
                                empty = 1;
                                until = self.soon(self.limits.sensor);
                                if methods.iter().any(|m| m == "face") {
                                    say_checking =
                                        Some((self.soon(self.limits.unsaid), CHECKING_FACE_LINE));
                                }
                                continue;
                            }
                            Asked::NoUse => {}
                            Asked::Over(ended) => return Ok(ended),
                        }
                    } else {
                        // A PIN this attempt does not offer is wiped, not kept for later
                        // (`a_pin_that_the_new_attempt_does_not_offer_is_not_sent`).
                        answer = None;
                        if other {
                            self.conversation.info(announcement(&methods));
                        }
                    }
                    until = self.soon(self.limits.wait);
                }
            }
        }
    }
}

/// Whether the module shows messages, when the program that asks set `PAM_SILENT` as `silent` says.
///
/// `sudo` always hears them. The `sudo` of Ubuntu 26.04 (sudo-rs 0.2.13) sets the flag for every
/// command that opens no login shell, and then the person was told neither that the PIN was wrong nor
/// that it is locked, for how long, and that the password still works. Any other program that asks
/// for silence gets it.
#[must_use]
pub fn speaks(silent: bool, context: Option<&str>) -> bool {
    !silent || context == Some("sudo")
}

/// The PAM code of the Agent's `result`, telling the person what happened (ADR-0023, amendment of
/// 2026-11-21, point 5).
fn outcome(
    result: &str,
    reason: &str,
    seconds: u32,
    pin_sent: bool,
    context: &str,
    conversation: &mut dyn Conversation,
) -> Code {
    match (result, reason) {
        ("success", _) => Code::Success,
        ("locked-out", _) => {
            let minutes = seconds.div_ceil(60).max(1);
            conversation.error(&format!(
                "Too many wrong PINs. Your PIN is locked for {minutes} minute{}. Use your account password.",
                if minutes == 1 { "" } else { "s" }
            ));
            // No PIN is of use now, so the stack goes on to the password (ADR-0023, #805). KDE's lock
            // screen would add the password to the PIN that is still in its field: it empties the field
            // when the attempt fails, and the next attempt goes to the password.
            if context == LOCK_SCREEN {
                Code::Denied
            } else {
                Code::Unavailable
            }
        }
        // Nobody answered before the Agent's own deadline: no clear answer, so the password.
        ("failure", "timeout") | ("cancelled", _) => Code::Unavailable,
        ("failure", _) => {
            conversation.error(if pin_sent {
                WRONG_PIN
            } else {
                "Not recognised."
            });
            Code::Denied
        }
        _ => Code::Unavailable,
    }
}

#[cfg(test)]
mod tests;
