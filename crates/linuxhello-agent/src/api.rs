//! The Agent's request layer for the state API: what a caller may ask, and how it is asked.
//!
//! The D-Bus glue (a later change) reads the caller's uid from the bus peer credentials and
//! calls these methods with plain text arguments. Each method first refuses a caller whose uid
//! could not be read, then validates every argument as wire strings, and only then calls the
//! [`StateStore`], so a malformed request never changes state. Answers and notifications carry
//! canonical wire strings built from the store's values, never the caller's own text.
//!
//! Security property: `caller_without_peer_credentials_is_refused` (P-02).
//!
//! C4 component: `dbusApi` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use linuxhello_dbus::{
    AuthMethod, PromptId, PromptReason, PromptResult, PromptState, SignIn, SignInPart, SIGNALS,
};
use linuxhello_tpm_provider::wire::TpmLimits;

use crate::audit::{Action, Audit, Event};
use crate::credindex::CredentialIndex;
use crate::enrolround::{covers, Round};
use crate::methods::pin::{pause_of, paused_for, KeyProbe};
use crate::orchestrator::Cancel;
use crate::passkeylist::{Locks, Numbered, OpenList};
use crate::pinlock::service::{wall_clock_seconds, LockStatus, PinLockService};
use crate::pinlock::{EarlyEnd, Pause};
use crate::pinsocket::{PinSocket, PinTarget, Process};
use crate::policy::load::Policy;
use crate::policy::schema::parse_layer;
use crate::policy::user_store::{StoreError, UserPolicyStore, MAX_POLICY_BYTES};
use crate::policy::view::PinRules;
use crate::policy::MethodRule;
use crate::state::{Config, Error as StateError, Outcome, Peer, StateStore, Update};

/// The longest D-Bus bus name, in bytes.
const MAX_PEER_NAME: usize = 255;

/// How a status call learns what only the TPM knows: whether a user's PIN key still loads
/// (`tpm-cleared`) and how many wrong tries it has counted (`pin-paused`, `pin-pause-near`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAnswer {
    /// Ask the key probe, here and now. The probe may wait for the TPM provider.
    Ask,
    /// The answers the caller got from the probe before, outside the Agent's state lock (R-20,
    /// #362); `None` when nobody could tell.
    Known {
        /// `Some(false)` when the key does not load.
        loads: Option<bool>,
        /// The TPM's count and limits.
        limits: Option<TpmLimits>,
        /// Whether the TPM is emulated in software.
        software: Option<bool>,
    },
}

/// What a person confirms with the account password, or root does without it.
#[derive(Clone, Copy, Debug)]
enum Confirmed {
    /// The destructive reset.
    Reset,
    /// The end of a PIN lock and of the pause of every PIN, which the TPM's count says is this one.
    PinLockEnd(Pause),
}

/// Who is calling, as the bus told us.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caller {
    /// The caller's uid from the bus peer credentials, or `None` when the bus could not give
    /// it. A caller without a uid is refused.
    pub uid: Option<u32>,
    /// The unique bus name of the caller's connection, such as `:1.42`, as the bus daemon gave
    /// it (never chosen by the caller), or `None` when the message had no sender. It tells two
    /// processes of one uid apart in the audit trail; it is not an identity and decides nothing.
    pub peer: Option<PeerName>,
}

/// The longest unique bus name kept, in bytes.
const PEER_NAME_BYTES: usize = 32;

/// A unique bus name such as `:1.42`: a colon, then digits and dots, at most 32 bytes. The bus
/// daemon assigns it, and a value of this type has no other form, so no text of a caller's own
/// can travel in it (`audit_peer_is_only_ever_a_unique_bus_name`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerName {
    /// The bytes of the name; only the first `len` are in use.
    bytes: [u8; PEER_NAME_BYTES],
    /// How many bytes of `bytes` are the name.
    len: u8,
}

impl PeerName {
    /// The name, or `None` when `name` does not have the form of a unique bus name.
    pub fn new(name: &str) -> Option<Self> {
        let rest = name.strip_prefix(':')?;
        let valid = name.len() <= PEER_NAME_BYTES
            && !rest.is_empty()
            && rest.bytes().all(|b| b.is_ascii_digit() || b == b'.');
        if !valid {
            return None;
        }
        let mut bytes = [0_u8; PEER_NAME_BYTES];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        Some(Self {
            bytes,
            len: u8::try_from(name.len()).ok()?,
        })
    }

    /// The name as text.
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or("")
    }
}

/// The `context` value of `PromptStarted` for the prompt of a CTAP request (#568): a value of
/// the signal only, not an authentication context of the policy.
pub const PASSKEY_PROMPT: &str = "passkey";

/// The opener name of the prompts the Agent opens itself. It does not start with `:`, so no bus
/// connection has it, and no caller passes the opener check for such a prompt.
pub const AGENT_OPENER: &str = "linuxhello-agent";

/// The argument of `Authenticate` for polkit's administrator window, KDE's "Authentication Required" (ADR-0027,
/// amendment of 2026-12-29, second part; #799). It is no context of the policy: the rules are those of
/// `sudo`. polkit's helper, which is root, names behind a colon the process that shows the window:
/// `admin-window:4711`. Whoever else calls is that process itself.
pub const ADMIN_WINDOW: &str = "admin-window";

/// What `context` says about the administrator window: `None` when it is something else, and else the process that a
/// helper names. Digits alone, without a sign or a zero in front, so that one process has one name
/// (`the_admin_window_names_who_shows_it_in_one_way`).
fn admin_window(context: &str) -> Option<Option<u32>> {
    let rest = context.strip_prefix(ADMIN_WINDOW)?;
    if rest.is_empty() {
        return Some(None);
    }
    let digits = rest.strip_prefix(':')?;
    let pid: u32 = digits.parse().ok()?;
    (pid > 0 && pid.to_string() == digits).then_some(Some(pid))
}

/// The policy context whose rules hold for [`ADMIN_WINDOW`] (`the_admin_window_follows_the_rules_of_sudo`).
const ADMIN_WINDOW_RULES: &str = "sudo";

/// For which users the Agent waits for the account password now, because it has asked polkit for a reset or for the
/// early end of a lock or a pause, and how many such questions are open. polkit asks through the same PAM service for
/// every action and does not tell it which one, so meanwhile the administrator window gets no method for that person:
/// else the PIN would answer where the password is meant
/// (`while_the_agent_waits_for_the_password_the_admin_window_gets_no_method`).
#[derive(Clone, Debug, Default)]
pub struct PasswordWaits(Arc<Mutex<HashMap<u32, usize>>>);

impl PasswordWaits {
    /// Notes that the Agent waits for the account password of `uid`, until what this returns is dropped. Call it
    /// before polkit is asked: the window for that question can only open afterwards.
    #[must_use]
    pub fn begin(&self, uid: u32) -> PasswordWait {
        *self.counts().entry(uid).or_default() += 1;
        PasswordWait {
            waits: self.clone(),
            uid,
        }
    }

    /// Whether the Agent waits for the account password of `uid`.
    #[must_use]
    pub fn waits_for(&self, uid: u32) -> bool {
        self.counts().contains_key(&uid)
    }

    /// The counts. A thread that panicked while it held them left them whole: each change is one step.
    fn counts(&self) -> MutexGuard<'_, HashMap<u32, usize>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One open question for the account password; it ends when this is dropped, by a panic too.
#[derive(Debug)]
pub struct PasswordWait {
    /// Where it is counted.
    waits: PasswordWaits,
    /// Whose password it is.
    uid: u32,
}

impl Drop for PasswordWait {
    /// Counts the question off, and forgets the user with the last one.
    fn drop(&mut self) {
        let mut counts = self.waits.counts();
        if let Some(count) = counts.get_mut(&self.uid) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.uid);
            }
        }
    }
}

/// Why the request layer refused a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiError {
    /// The caller may not do this, has no readable credentials, or the prompt is unknown.
    Denied,
    /// A limit of the state store is reached.
    LimitReached,
    /// An argument is not valid: a prompt id, signal name, value or peer name.
    InvalidArgument,
    /// The caller's own policy text does not follow the schema. The text is the parser's message
    /// about that text (the offending key or line and what is wrong with it); it is built from the
    /// caller's text alone, never from an admin layer or another user's layer.
    InvalidPolicy(String),
    /// The requested service (e.g. user policy store) is not available.
    Unavailable,
    /// What the Agent stored for the caller cannot be read: the caller can store a new layer.
    Damaged,
}

impl From<StoreError> for ApiError {
    /// A text the store refuses (it does not parse or is too long) is an invalid argument; a store
    /// that cannot read or write its files is unavailable.
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Invalid | StoreError::TooLarge => ApiError::InvalidArgument,
            StoreError::Unavailable | StoreError::Unsynced => ApiError::Unavailable,
            StoreError::Damaged => ApiError::Damaged,
        }
    }
}

impl From<StateError> for ApiError {
    /// Maps each refusal of the store to the same refusal of the API.
    fn from(error: StateError) -> Self {
        match error {
            StateError::Denied => ApiError::Denied,
            StateError::LimitReached => ApiError::LimitReached,
        }
    }
}

/// A signal to send to one subscribed peer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    /// The peer to send it to, and nobody else.
    pub peer: Peer,
    /// The signal name, from `linuxhello_dbus::SIGNALS`.
    pub signal: &'static str,
    /// The prompt it is about.
    pub prompt_id: String,
    /// The signal's values as canonical wire strings; empty when no method is active.
    pub values: Vec<String>,
}

/// The state of a prompt as wire strings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateReply {
    /// The methods that can be used now.
    pub methods: Vec<String>,
    /// The methods that are running, none when the list is empty.
    pub active: Vec<String>,
    /// What the prompt is doing.
    pub state: String,
    /// How the attempt ended, once it has.
    pub result: Option<String>,
    /// Why it ended so; empty when there is nothing to add or no result yet.
    pub reason: String,
    /// Seconds until another attempt may be made; zero unless the result is `locked-out`.
    pub retry_after: u32,
}

/// An authentication that may start: who opened the prompt, for whom, by which rule.
#[derive(Debug)]
pub struct AuthStart {
    /// The user who opened the prompt, which keys it in the store.
    pub opener_uid: u32,
    /// The prompt.
    pub prompt: PromptId,
    /// The user being authenticated.
    pub subject: u32,
    /// The policy context, without the part that may stand behind it in the argument.
    pub context: String,
    /// Which part of the sign-in was asked for.
    pub part: SignInPart,
    /// Whether polkit's administrator window asks ([`ADMIN_WINDOW`]).
    pub admin_window: bool,
    /// The process that shows that window, when root named it.
    pub shown_by: Option<u32>,
    /// The methods the context allows for the subject, and how many must succeed.
    pub rule: MethodRule,
    /// Set when the prompt closes; the orchestrator stops at once.
    pub stop: Cancel,
    /// Which job this is: its reports reach the prompt only while this is the prompt's current
    /// job ([`Api::job_report`], review finding R-21).
    pub generation: u64,
}

/// What a started `SetPin` or `ChangePin` needs to run.
pub struct PinStart {
    /// The user who opened the prompt, which keys it in the store.
    pub opener_uid: u32,
    /// The prompt.
    pub prompt: PromptId,
    /// The user whose PIN it is: always the caller.
    pub subject: u32,
    /// The PIN rules of the policy.
    pub rules: PinRules,
    /// Whether the policy asks for a hardware TPM before a first PIN is set.
    pub hardware_tpm: bool,
    /// Where to note that the Agent waits for the subject's account password while polkit asks for it.
    pub waits: PasswordWaits,
    /// Set when the prompt closes; the job stops at once.
    pub stop: Cancel,
    /// Which job this is: its reports reach the prompt only while this is the prompt's current
    /// job ([`Api::job_report`], review finding R-21).
    pub generation: u64,
}

/// A face test the caller may start: whose, and how to stop it (ADR-0027, point 3).
#[derive(Clone, Debug)]
pub struct FaceTestStart {
    /// The user who opened the prompt, and whose face is tested.
    pub opener_uid: u32,
    /// The prompt.
    pub prompt: PromptId,
    /// Set when the prompt closes; the test stops at once.
    pub stop: Cancel,
    /// Which job this is: its reports reach the prompt only while this is the prompt's current
    /// job ([`Api::job_report`], review finding R-21).
    pub generation: u64,
}

/// A reset the caller may start: whose, and how to stop it (ADR-0027, point 5).
#[derive(Clone, Debug)]
pub struct ResetStart {
    /// The user who opened the prompt, which keys it in the store.
    pub opener_uid: u32,
    /// The prompt.
    pub prompt: PromptId,
    /// The user whose enrolment is reset.
    pub subject: u32,
    /// Whether polkit must be asked first: for anyone but root.
    pub needs_polkit: bool,
    /// Where to note that the Agent waits for the subject's account password while polkit asks for it.
    pub waits: PasswordWaits,
    /// Set when the prompt closes; the job stops at once.
    pub stop: Cancel,
    /// Which job this is: its reports reach the prompt only while this is the prompt's current
    /// job ([`Api::job_report`], review finding R-21).
    pub generation: u64,
}

/// One condition of `GetStatus`, with the detail only root sees.
struct StatusItem {
    /// The code, from the closed set of `linuxhello_dbus::status`.
    code: String,
    /// How serious it is.
    severity: linuxhello_dbus::status::Severity,
    /// The fixed sentence for the code.
    sentence: String,
    /// What the loader says, which names a file; for root only.
    detail: Option<String>,
}

/// The PIN rules a client shows in its dialog, as wire values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinRulesReply {
    /// Shortest allowed PIN.
    pub min_length: u32,
    /// Longest allowed PIN.
    pub max_length: u32,
    /// The character classes a PIN must contain: `digits`, `lowercase`, `uppercase`, `special`.
    pub required: Vec<String>,
    /// The character classes a PIN must not contain.
    pub disallowed: Vec<String>,
}

/// How many authentications and PIN jobs one user may have running at once. A user may open 64
/// prompts; a job holds threads (and Howdy a Python process), the Agent's unit allows 128 threads
/// for everybody, and a person needs one or two at a time (review finding R-05, #348).
pub const MAX_RUNNING_PER_USER: usize = 8;

/// How many jobs root may have running at once: the login screen and PAM open prompts as root for
/// many users, so it gets a larger budget of its own, still well below the unit's 128 tasks.
pub const MAX_RUNNING_FOR_ROOT: usize = 32;

/// The request layer over a [`StateStore`].
pub struct Api {
    /// The per-prompt state and its access rules.
    store: StateStore,
    /// The user policy layer.
    user_policies: Option<UserPolicyStore>,
    /// The audit trail of refusals and policy changes.
    audit: Arc<Audit>,
    /// The jobs that are running, by the user who opened the prompt and its id: the flag that stops
    /// the job when the prompt closes, and the job's generation, which its reports must carry.
    running: HashMap<(u32, PromptId), (Cancel, u64)>,
    /// Jobs that were stopped because their prompt closed or was opened again, and have not
    /// reported yet, by generation: the user who opened the prompt and the user it is for. They
    /// still hold a thread, so they count against the budget, but nothing they report reaches a
    /// prompt (`a_result_of_a_replaced_prompts_job_does_not_land_on_the_new_prompt`).
    retiring: HashMap<u64, (u32, u32)>,
    /// The generation of the next job.
    next_generation: u64,
    /// The user each running job authenticates, for the budget of root's jobs.
    running_subject: HashMap<(u32, PromptId), u32>,
    /// What each running job does, for the audit record of its end.
    running_action: HashMap<(u32, PromptId), Action>,
    /// For whom the Agent waits for the account password now.
    password_waits: PasswordWaits,
    /// The PIN lock, when the Agent has one.
    pin_lock: Option<Arc<PinLockService>>,
    /// What says whether a user's PIN key is still in the TPM, when the Agent has one.
    key_probe: Option<Arc<dyn KeyProbe>>,
    /// The time in seconds since the Unix epoch; the wall clock, replaced in tests.
    clock: fn() -> u64,
    /// The connections that called `WatchPrompts`, with their uid (ADR-0014, amendment of
    /// 2026-11-22).
    watchers: Vec<(u32, Peer)>,
    /// The time [`Api::advance`] was told last.
    now: std::time::Duration,
    /// The lists of passkeys that a PIN opened, by the user who opened the prompt and its id.
    passkey_lists: HashMap<(u32, PromptId), OpenList>,
    /// The rounds of changes to fingers and the face that a PIN opened, by the user who opened the prompt
    /// and its id (ADR-0027, amendment of 2026-12-28).
    rounds: HashMap<(u32, PromptId), Round>,
    /// The moments that close every open list of passkeys.
    locks: Arc<Locks>,
}

/// Whether the prompt that `uid` opened is still there.
fn store_has(store: &StateStore, uid: u32, prompt: &PromptId) -> bool {
    store.subject_of(uid, prompt, None).is_ok()
}

/// The most connections of one user that may watch for prompts.
const MAX_WATCHERS_PER_USER: usize = 4;

impl Api {
    /// An API over an empty store with the given settings.
    pub fn new(config: Config) -> Self {
        Self {
            store: StateStore::new(config),
            user_policies: None,
            audit: Arc::new(Audit::none()),
            running: HashMap::new(),
            retiring: HashMap::new(),
            password_waits: PasswordWaits::default(),
            next_generation: 1,
            running_subject: HashMap::new(),
            running_action: HashMap::new(),
            pin_lock: None,
            key_probe: None,
            clock: wall_clock_seconds,
            watchers: Vec::new(),
            now: std::time::Duration::ZERO,
            passkey_lists: HashMap::new(),
            rounds: HashMap::new(),
            locks: Arc::default(),
        }
    }

    /// An API whose open lists of passkeys end at each moment that `locks` counts.
    #[must_use]
    pub fn with_locks(self, locks: Arc<Locks>) -> Self {
        Self { locks, ..self }
    }

    /// An API with the Agent's PIN lock, which `GetStatus` reads.
    #[must_use]
    pub fn with_pin_lock(self, pin_lock: Option<PinLockService>) -> Self {
        self.with_shared_pin_lock(pin_lock.map(Arc::new))
    }

    /// An API with a PIN lock that something else holds too, such as the PIN method.
    #[must_use]
    pub fn with_shared_pin_lock(self, pin_lock: Option<Arc<PinLockService>>) -> Self {
        Self { pin_lock, ..self }
    }

    /// An API that asks `key_probe` whether a user's PIN key is still in the TPM, for the status.
    #[must_use]
    pub fn with_key_probe(self, key_probe: Option<Arc<dyn KeyProbe>>) -> Self {
        Self { key_probe, ..self }
    }

    /// An API that reads the time from `clock` (seconds since the Unix epoch) instead of the wall
    /// clock, for tests.
    #[must_use]
    pub fn with_clock(self, clock: fn() -> u64) -> Self {
        Self { clock, ..self }
    }

    /// An API that records its refusals and policy changes in `audit`.
    pub fn with_audit(self, audit: Audit) -> Self {
        Self {
            audit: Arc::new(audit),
            ..self
        }
    }

    /// The audit trail, for a job that records something from its own thread.
    pub fn audit_handle(&self) -> Arc<Audit> {
        Arc::clone(&self.audit)
    }

    /// What says that a screen was locked.
    pub fn locks_handle(&self) -> Arc<Locks> {
        Arc::clone(&self.locks)
    }

    /// Records the refusal in `result`, if it is one, and returns the result unchanged. A
    /// refusal is recorded with the caller's uid and its reason only; an unavailable service is
    /// not a refusal of the caller.
    pub(crate) fn audited<T>(
        &self,
        caller: &Caller,
        result: Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let peer = caller.peer;
        match result {
            Err(ApiError::Denied) => self.audit.record(Event::denied(caller.uid).with_peer(peer)),
            Err(ApiError::LimitReached) => self
                .audit
                .record(Event::limit_reached(caller.uid).with_peer(peer)),
            Err(ApiError::InvalidArgument | ApiError::InvalidPolicy(_)) => {
                self.audit
                    .record(Event::invalid_argument(caller.uid).with_peer(peer));
            }
            Err(ApiError::Unavailable | ApiError::Damaged) | Ok(_) => {}
        }
        result
    }

    /// The effective policy of `uid`, read from the admin layers and the user's layer now. A
    /// policy that falls back to PIN-only is audited, with the uid and which layer was to blame,
    /// and is returned as the PIN-only state: the caller decides from it exactly as from a
    /// sound one (`pin_only_fallback_is_audited_with_its_reason`). The policy is read on every
    /// call; caching it is #151.
    ///
    /// # Errors
    ///
    /// [`ApiError::Unavailable`] when the Agent has no policy store.
    pub fn policy_of(&self, uid: u32) -> Result<Policy, ApiError> {
        let store = self.user_policies.as_ref().ok_or(ApiError::Unavailable)?;
        let policy = store.policy_of(uid);
        if let Policy::PinOnly(pin_only) = &policy {
            self.audit
                .record(Event::policy_pin_only(uid, pin_only.fault));
        }
        Ok(policy)
    }

    /// An API with a user policy store.
    pub fn with_user_policy_store(self, store: Option<UserPolicyStore>) -> Self {
        Self {
            user_policies: store,
            ..self
        }
    }

    /// Gives the request layer the time (a monotonic time, such as the time since the Agent
    /// started) and closes the prompts that have had no report for longer than the store's
    /// `max_idle`. Returns how many it closed. Not a request of a caller, so not audited.
    pub fn advance(&mut self, now: std::time::Duration) -> usize {
        self.now = self.now.max(now);
        let closed = self.store.advance(now);
        self.stop_orphans();
        closed
    }

    /// Opens a prompt owned by the caller.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid or when the store refuses;
    /// [`ApiError::InvalidArgument`] for a prompt id that is not valid;
    /// [`ApiError::LimitReached`] when the caller has too many prompts open.
    pub fn open_prompt(
        &mut self,
        caller: Caller,
        prompt_id: &str,
        subject_uid: Option<u32>,
    ) -> Result<(), ApiError> {
        let result = self.open_prompt_unaudited(&caller, prompt_id, subject_uid);
        self.audited(&caller, result)
    }

    /// Opens a prompt owned by the caller and remembers `opener`, the unique bus name of the
    /// connection that asked, so that [`Api::peer_left`] can remove the prompt when that
    /// connection leaves the bus. The rules are those of [`Api::open_prompt`], and the opener may
    /// reopen its own prompt (`opener_can_reopen_its_own_prompt`).
    ///
    /// # Errors
    ///
    /// Those of [`Api::open_prompt`], and [`ApiError::InvalidArgument`] for an `opener` that is
    /// not a unique bus name.
    pub fn open_prompt_from(
        &mut self,
        caller: Caller,
        opener: &str,
        prompt_id: &str,
        subject_uid: Option<u32>,
    ) -> Result<(), ApiError> {
        let result = self.open_prompt_from_unaudited(&caller, opener, prompt_id, subject_uid);
        self.audited(&caller, result)
    }

    /// The work of [`Api::open_prompt_from`], without the audit record.
    fn open_prompt_from_unaudited(
        &mut self,
        caller: &Caller,
        opener: &str,
        prompt_id: &str,
        subject_uid: Option<u32>,
    ) -> Result<(), ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let prompt = parse_prompt(prompt_id)?;
        if !opener.starts_with(':') || opener.len() > MAX_PEER_NAME {
            return Err(ApiError::InvalidArgument);
        }
        self.store
            .open_named(uid, Peer(opener.to_string()), &prompt, subject_uid)?;
        // A prompt opened again is a new prompt: the job of the old one is stopped.
        self.retire_job(uid, &prompt);
        Ok(())
    }

    /// The bus says the connection `peer` left: removes the prompts it opened and its
    /// subscriptions, and returns how many of each together. Not a request of a caller, so not
    /// audited.
    pub fn peer_left(&mut self, peer: &str) -> usize {
        let peer = Peer(peer.to_string());
        self.watchers.retain(|(_, watcher)| *watcher != peer);
        let removed = self.store.drop_opener(&peer) + self.store.drop_subscriber(&peer);
        self.stop_orphans();
        removed
    }

    /// The work of [`Api::open_prompt`], without the audit record.
    fn open_prompt_unaudited(
        &mut self,
        caller: &Caller,
        prompt_id: &str,
        subject_uid: Option<u32>,
    ) -> Result<(), ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let prompt = parse_prompt(prompt_id)?;
        self.store.open(uid, &prompt, subject_uid)?;
        self.retire_job(uid, &prompt);
        Ok(())
    }

    /// Applies one change to a prompt and returns the notifications to send, one per
    /// subscribed peer, in the order they subscribed.
    ///
    /// `signal` is one of the names in `linuxhello_dbus::SIGNALS`. `MethodsAvailable` takes
    /// any number of different methods, `ActiveMethods` the same, `State` exactly one value and
    /// `Result` one to three: the result, its reason and the seconds to wait.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid or when the store refuses;
    /// [`ApiError::InvalidArgument`] for a prompt id, signal name or value that is not valid.
    pub fn report_state(
        &mut self,
        caller: Caller,
        prompt_id: &str,
        signal: &str,
        values: &[&str],
    ) -> Result<Vec<Notification>, ApiError> {
        let result = self.report_state_unaudited(&caller, prompt_id, signal, values);
        self.audited(&caller, result)
    }

    /// The work of [`Api::report_state`], without the audit record.
    fn report_state_unaudited(
        &mut self,
        caller: &Caller,
        prompt_id: &str,
        signal: &str,
        values: &[&str],
    ) -> Result<Vec<Notification>, ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let prompt = parse_prompt(prompt_id)?;
        self.require_opener(caller, uid, &prompt)?;
        let signal = SIGNALS
            .iter()
            .find(|spec| spec.name == signal)
            .map(|spec| spec.name)
            .ok_or(ApiError::InvalidArgument)?;
        let update = parse_update(signal, values)?;
        let wire = wire_values(&update);
        let peers = self.store.report(uid, &prompt, update)?;
        Ok(peers
            .into_iter()
            .map(|peer| Notification {
                peer,
                signal,
                prompt_id: prompt_id.to_string(),
                values: wire.clone(),
            })
            .collect())
    }

    /// The current state of a prompt, as wire strings.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid, when the store refuses, and for an unknown
    /// prompt; [`ApiError::InvalidArgument`] for a prompt id that is not valid.
    pub fn get_state(&self, caller: Caller, prompt_id: &str) -> Result<StateReply, ApiError> {
        let result = self.get_state_unaudited(&caller, prompt_id);
        self.audited(&caller, result)
    }

    /// The work of [`Api::get_state`], without the audit record.
    fn get_state_unaudited(
        &self,
        caller: &Caller,
        prompt_id: &str,
    ) -> Result<StateReply, ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let prompt = parse_prompt(prompt_id)?;
        let snapshot = self.store.get(uid, &prompt)?;
        Ok(StateReply {
            methods: snapshot
                .methods
                .iter()
                .map(|m| m.as_wire().to_string())
                .collect(),
            active: snapshot
                .active
                .iter()
                .map(|m| m.as_wire().to_string())
                .collect(),
            state: snapshot.state.as_wire().to_string(),
            result: snapshot.result.map(|o| o.result.as_wire().to_string()),
            reason: snapshot
                .result
                .map_or(String::new(), |o| o.reason.as_wire().to_string()),
            retry_after: snapshot.result.map_or(0, |o| o.retry_after),
        })
    }

    /// Subscribes a peer, given by its unique bus name such as `:1.7`, to a prompt.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid or when the store refuses;
    /// [`ApiError::InvalidArgument`] for a prompt id or peer name that is not valid;
    /// [`ApiError::LimitReached`] when the prompt has too many subscribers.
    pub fn subscribe(
        &mut self,
        caller: Caller,
        peer: &str,
        prompt_id: &str,
    ) -> Result<(), ApiError> {
        let result = self.subscribe_unaudited(&caller, peer, prompt_id);
        self.audited(&caller, result)
    }

    /// The work of [`Api::subscribe`], without the audit record.
    fn subscribe_unaudited(
        &mut self,
        caller: &Caller,
        peer: &str,
        prompt_id: &str,
    ) -> Result<(), ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let prompt = parse_prompt(prompt_id)?;
        if !peer.starts_with(':') || peer.len() > MAX_PEER_NAME {
            return Err(ApiError::InvalidArgument);
        }
        Ok(self.store.subscribe(uid, Peer(peer.to_string()), &prompt)?)
    }

    /// Stops the signals of a prompt to the caller's connection `peer`. A connection that was
    /// not subscribed is not an error. The prompt must be one the caller may read, as for
    /// [`Api::subscribe`].
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid or for a prompt the caller may not read;
    /// [`ApiError::InvalidArgument`] for a prompt id or a peer that is not valid.
    pub fn unsubscribe(
        &mut self,
        caller: Caller,
        peer: &str,
        prompt_id: &str,
    ) -> Result<(), ApiError> {
        let result = self.unsubscribe_unaudited(&caller, peer, prompt_id);
        self.audited(&caller, result)
    }

    /// The work of [`Api::unsubscribe`], without the audit record.
    fn unsubscribe_unaudited(
        &mut self,
        caller: &Caller,
        peer: &str,
        prompt_id: &str,
    ) -> Result<(), ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let prompt = parse_prompt(prompt_id)?;
        if !peer.starts_with(':') || peer.len() > MAX_PEER_NAME {
            return Err(ApiError::InvalidArgument);
        }
        Ok(self
            .store
            .unsubscribe(uid, &Peer(peer.to_string()), &prompt)?)
    }

    /// The `Closed` signals owed to the peers of the prompts that closed since the last call:
    /// one per subscriber, each naming only the prompt (`a_subscriber_is_told_when_the_prompt_closes`).
    pub fn take_closures(&mut self) -> Vec<Notification> {
        self.store
            .take_closed()
            .into_iter()
            .flat_map(|closure| {
                let prompt_id = closure.prompt.as_str().to_string();
                closure
                    .subscribers
                    .into_iter()
                    .map(move |peer| Notification {
                        peer,
                        signal: "Closed",
                        prompt_id: prompt_id.clone(),
                        values: Vec::new(),
                    })
            })
            .collect()
    }

    /// Closes a prompt opened by the caller.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid or unless the caller opened the prompt;
    /// [`ApiError::InvalidArgument`] for a prompt id that is not valid.
    pub fn close_prompt(&mut self, caller: Caller, prompt_id: &str) -> Result<(), ApiError> {
        let result = self.close_prompt_unaudited(&caller, prompt_id);
        self.audited(&caller, result)
    }

    /// The work of [`Api::close_prompt`], without the audit record.
    fn close_prompt_unaudited(&mut self, caller: &Caller, prompt_id: &str) -> Result<(), ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let prompt = parse_prompt(prompt_id)?;
        self.require_opener(caller, uid, &prompt)?;
        self.store.close(uid, &prompt)?;
        self.stop_orphans();
        Ok(())
    }

    /// Returns the caller's user policy as TOML text.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid;
    /// [`ApiError::Unavailable`] if the user policy store is not configured.
    pub fn get_user_policy(&self, caller: Caller) -> Result<String, ApiError> {
        let result = self.get_user_policy_unaudited(&caller);
        self.audited(&caller, result)
    }

    /// The work of [`Api::get_user_policy`], without the audit record.
    fn get_user_policy_unaudited(&self, caller: &Caller) -> Result<String, ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let store = self.user_policies.as_ref().ok_or(ApiError::Unavailable)?;
        store.get(uid).map_err(ApiError::from)
    }

    /// Refuses a job when `uid` already has [`MAX_RUNNING_PER_USER`] running: a user may open many
    /// prompts, but each running job holds threads, and the Agent's unit allows 128 for everybody
    /// (`a_user_cannot_run_more_jobs_than_the_limit`, review finding R-05, #348).
    ///
    /// Root opens prompts for many users (the login screen, PAM), so for root the budget is per
    /// subject: each user has [`MAX_RUNNING_PER_USER`] jobs of root's running for them, and root's
    /// jobs together stay under [`MAX_RUNNING_FOR_ROOT`], below the unit's task limit. One user's
    /// slow prompts then cannot use up what another user's login needs
    /// (`root_has_a_budget_per_user_and_a_ceiling`).
    fn require_room_for_a_job(&self, uid: u32, subject: u32) -> Result<(), ApiError> {
        let retiring = self.retiring.values().filter(|(owner, _)| *owner == uid);
        let owned = self
            .running
            .keys()
            .filter(|(owner, _)| *owner == uid)
            .count()
            + retiring.count();
        let full = if uid == 0 {
            let for_subject = self
                .running_subject
                .iter()
                .filter(|((owner, _), user)| *owner == 0 && **user == subject)
                .count()
                + self
                    .retiring
                    .values()
                    .filter(|(owner, user)| *owner == 0 && *user == subject)
                    .count();
            for_subject >= MAX_RUNNING_PER_USER || owned >= MAX_RUNNING_FOR_ROOT
        } else {
            owned >= MAX_RUNNING_PER_USER
        };
        if full {
            return Err(ApiError::LimitReached);
        }
        Ok(())
    }

    /// Refuses a caller that is not the connection that opened the prompt
    /// (`only_the_opener_may_report_or_close_a_prompt`, ADR-0014 amendment of 2026-11-22).
    fn require_opener(&self, caller: &Caller, uid: u32, prompt: &PromptId) -> Result<(), ApiError> {
        let peer = caller.peer.map(|p| Peer(p.as_str().to_string()));
        Ok(self.store.check_opener(uid, prompt, peer.as_ref())?)
    }

    /// Registers the connection `peer` of the caller as a watcher, which is told by
    /// `PromptStarted` when a prompt it may read starts (ADR-0014, amendment of 2026-11-22). A
    /// second call from the same connection changes nothing.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid; [`ApiError::LimitReached`] when the user already
    /// has four watching connections.
    pub fn watch_prompts(&mut self, caller: Caller, peer: &str) -> Result<(), ApiError> {
        let result = self.watch_prompts_unaudited(&caller, peer);
        self.audited(&caller, result)
    }

    /// The work of [`Api::watch_prompts`], without the audit record.
    fn watch_prompts_unaudited(&mut self, caller: &Caller, peer: &str) -> Result<(), ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let peer = Peer(peer.to_string());
        if self.watchers.iter().any(|(_, p)| *p == peer) {
            return Ok(());
        }
        if self.watchers.iter().filter(|(u, _)| *u == uid).count() >= MAX_WATCHERS_PER_USER {
            return Err(ApiError::LimitReached);
        }
        self.watchers.push((uid, peer));
        Ok(())
    }

    /// Opens the prompt of the CTAP request `request` of `subject`, the key's owner the Agent
    /// admitted, and returns it with the `PromptStarted` signals to send (ADR-0025, decision 6;
    /// ADR-0033, decision 3; #568). The prompt is the subject's own: opener uid `subject`, so
    /// that only the subject's watchers are told and only the subject can read it, and opener
    /// [`AGENT_OPENER`], a name no bus connection can have, so that no process, the subject's
    /// included, can report on or close it
    /// (`the_passkey_prompt_is_announced_only_to_the_key_owner`,
    /// `no_process_can_report_on_or_close_a_passkey_prompt`). Not opened as root, because the
    /// prompt hosts read root's prompts. Not reachable from a bus member.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] when a process of the subject holds a prompt of the same id, and
    /// [`ApiError::LimitReached`] when the subject has too many prompts open. The request then
    /// ends without a prompt and with an error (fail closed).
    pub fn open_agent_prompt(
        &mut self,
        subject: u32,
        request: u32,
    ) -> Result<(PromptId, Vec<Notification>), ApiError> {
        let prompt = PromptId::derive(
            linuxhello_dbus::CTAP_ACCOUNT,
            &subject.to_string(),
            &request.to_string(),
        );
        self.store.open_named(
            subject,
            Peer(AGENT_OPENER.to_string()),
            &prompt,
            Some(subject),
        )?;
        let notes = self.started_notes(subject, &prompt, PASSKEY_PROMPT);
        Ok((prompt, notes))
    }

    /// Closes a prompt [`Api::open_agent_prompt`] opened, so that [`Api::take_closures`] tells
    /// its subscribers (`a_passkey_prompt_closes_when_its_request_ends`). A prompt already gone
    /// is not an error.
    pub fn close_agent_prompt(&mut self, subject: u32, prompt: &PromptId) {
        let ours = self
            .store
            .check_opener(subject, prompt, Some(&Peer(AGENT_OPENER.to_string())))
            .is_ok();
        if ours {
            let _ = self.store.close(subject, prompt);
        }
    }

    /// The `PromptStarted` signals for a prompt that `opener_uid` opened and that now starts in
    /// `context`: to a watcher of the same uid, and to a watcher whose uid is a prompt host when
    /// root opened it for the login screen (`a_watcher_is_told_when_its_own_prompt_starts`,
    /// `a_prompt_host_is_told_only_about_root_logins`).
    pub fn started_notes(
        &self,
        opener_uid: u32,
        prompt: &PromptId,
        context: &str,
    ) -> Vec<Notification> {
        self.watchers
            .iter()
            .filter(|(uid, _)| {
                *uid == opener_uid
                    || (opener_uid == 0 && context == "login" && self.store.is_prompt_host(*uid))
            })
            .map(|(_, peer)| Notification {
                peer: peer.clone(),
                signal: "PromptStarted",
                prompt_id: prompt.as_str().to_string(),
                values: vec![context.to_string()],
            })
            .collect()
    }

    /// Starts the authentication of a prompt (`Authenticate`, ADR-0023 amendment 2026-11-19):
    /// checks that the caller opened the prompt, which user it is for and what the policy of that
    /// user allows in `context` (which may name a part of the lock screen's sign-in, [`SignIn`], or the administrator
    /// window, [`ADMIN_WINDOW`]), and records that one authentication is running. The caller then
    /// runs the orchestrator with what this returns and reports through
    /// [`Api::agent_report`]. Only the connection that opened the prompt may ask.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid or connection name, for a prompt that is not the
    /// caller's, one that does not exist and one with no subject (one text for all);
    /// [`ApiError::InvalidArgument`] for a malformed id or a context that is not one of these;
    /// [`ApiError::LimitReached`] while an authentication of this prompt runs;
    /// [`ApiError::Unavailable`] without a policy store, and for the administrator window while the Agent waits for
    /// the account password of the prompt's user.
    pub fn begin_authentication(
        &mut self,
        caller: Caller,
        prompt_id: &str,
        context: &str,
    ) -> Result<AuthStart, ApiError> {
        let result = self.begin_authentication_unaudited(&caller, prompt_id, context);
        self.audited(&caller, result)
    }

    /// The work of [`Api::begin_authentication`], without the audit record.
    fn begin_authentication_unaudited(
        &mut self,
        caller: &Caller,
        prompt_id: &str,
        context: &str,
    ) -> Result<AuthStart, ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let prompt = parse_prompt(prompt_id)?;
        let named = admin_window(context);
        let (admin_window, shown_by) = (named.is_some(), named.flatten());
        // Only root may speak for another program.
        if shown_by.is_some() && uid != 0 {
            return Err(ApiError::Denied);
        }
        let context = if admin_window {
            ADMIN_WINDOW_RULES
        } else {
            context
        };
        let SignIn { context, part } = SignIn::parse(context).ok_or(ApiError::InvalidArgument)?;
        let peer = Peer(caller.peer.ok_or(ApiError::Denied)?.as_str().to_string());
        let subject = self
            .store
            .subject_of(uid, &prompt, Some(&peer))?
            .ok_or(ApiError::Denied)?;
        if admin_window && self.password_waits.waits_for(subject) {
            return Err(ApiError::Unavailable);
        }
        if self.running.contains_key(&(uid, prompt.clone())) {
            return Err(ApiError::LimitReached);
        }
        self.require_room_for_a_job(uid, subject)?;
        let rule = self.policy_of(subject)?.methods_for(context);
        let stop = Cancel::default();
        let generation = self.register_job(uid, &prompt, subject, &stop, Action::SignIn);
        Ok(AuthStart {
            opener_uid: uid,
            prompt,
            subject,
            context: context.to_string(),
            part,
            admin_window,
            shown_by,
            rule,
            stop,
            generation,
        })
    }

    /// Starts `SetPin` (`change` false) or `ChangePin` (`change` true), ADR-0021 amendment
    /// 2026-11-20. Only the connection that opened the prompt may ask, and only for its own user:
    /// a PIN is its owner's secret, so root cannot set or change another user's.
    /// `has_pin` says whether that user already has one.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid or connection name, for a prompt that is not the
    /// caller's, one that does not exist, and a prompt for another user (one text for all);
    /// [`ApiError::InvalidArgument`] for a malformed id, for `SetPin` when a PIN is set and for
    /// `ChangePin` when none is; [`ApiError::LimitReached`] while a job of this prompt runs;
    /// [`ApiError::Unavailable`] without a policy store.
    pub fn begin_pin_change(
        &mut self,
        caller: Caller,
        prompt_id: &str,
        change: bool,
        has_pin: bool,
    ) -> Result<PinStart, ApiError> {
        let result = self.begin_pin_change_unaudited(&caller, prompt_id, change, has_pin);
        self.audited(&caller, result)
    }

    /// The work of [`Api::begin_pin_change`], without the audit record.
    fn begin_pin_change_unaudited(
        &mut self,
        caller: &Caller,
        prompt_id: &str,
        change: bool,
        has_pin: bool,
    ) -> Result<PinStart, ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let prompt = parse_prompt(prompt_id)?;
        let peer = Peer(caller.peer.ok_or(ApiError::Denied)?.as_str().to_string());
        let subject = self
            .store
            .subject_of(uid, &prompt, Some(&peer))?
            .ok_or(ApiError::Denied)?;
        if subject != uid {
            return Err(ApiError::Denied);
        }
        // `SetPin` needs no PIN yet, `ChangePin` needs one.
        if has_pin != change {
            return Err(ApiError::InvalidArgument);
        }
        if self.running.contains_key(&(uid, prompt.clone())) {
            return Err(ApiError::LimitReached);
        }
        self.require_room_for_a_job(uid, subject)?;
        let policy = self.policy_of(subject)?;
        let (rules, hardware_tpm) = (policy.pin_rules(), policy.hardware_tpm_required());
        let stop = Cancel::default();
        let generation = self.register_job(
            uid,
            &prompt,
            subject,
            &stop,
            if change {
                Action::PinChange
            } else {
                Action::PinSet
            },
        );
        Ok(PinStart {
            opener_uid: uid,
            prompt,
            subject,
            rules,
            hardware_tpm,
            waits: self.password_waits.clone(),
            stop,
            generation,
        })
    }

    /// Starts `action`, one of the calls that ask for the caller's PIN, as [`Api::begin_pin_change`] does,
    /// and says whether an open round on this prompt stands in for the PIN
    /// (`in_an_open_round_no_change_asks_for_the_pin`). This is the one place that decides it.
    ///
    /// # Errors
    ///
    /// As [`Api::begin_pin_change`] with a PIN set, and [`ApiError::Denied`] on a prompt whose round has
    /// closed: its caller sends no PIN, and must hear at once that one is needed
    /// (`a_round_closes_at_a_lock_and_with_its_prompt`).
    pub fn begin_change(
        &mut self,
        caller: Caller,
        prompt_id: &str,
        has_pin: bool,
        action: Action,
    ) -> Result<(PinStart, bool), ApiError> {
        let (now, locks) = (self.now, self.locks.count());
        let key = caller.uid.zip(PromptId::parse(prompt_id));
        let round = key
            .and_then(|key| self.rounds.get(&key))
            .filter(|_| covers(action));
        let in_round = round.is_some();
        if round.is_some_and(|round| !round.allows(now, locks)) {
            return self.audited(&caller, Err(ApiError::Denied));
        }
        let start = self.begin_pin_change(caller, prompt_id, true, has_pin)?;
        self.set_job_action(start.opener_uid, &start.prompt, action);
        let key = (start.opener_uid, start.prompt.clone());
        if let Some(round) = self.rounds.get_mut(&key).filter(|_| in_round) {
            round.change_starts();
        }
        Ok((start, in_round))
    }

    /// Opens a round on the prompt of the job `generation`, whose PIN was right. `false` when that job is no
    /// longer the prompt's current one: it was closed or opened again.
    pub fn open_round(&mut self, uid: u32, prompt: &PromptId, generation: u64) -> bool {
        let key = (uid, prompt.clone());
        let current = self
            .running
            .get(&key)
            .is_some_and(|(_, running)| *running == generation);
        if current {
            self.rounds
                .insert(key, Round::new(self.now, self.locks.count()));
        }
        current
    }

    /// Closes the round of a prompt, if there is one.
    pub fn close_round(&mut self, uid: u32, prompt: &PromptId) {
        self.rounds.remove(&(uid, prompt.clone()));
    }

    /// Notes at `now` that the job `generation` of a prompt ended, which starts the minute of its round.
    pub fn change_ended(
        &mut self,
        uid: u32,
        prompt: &PromptId,
        generation: u64,
        now: std::time::Duration,
    ) {
        let key = (uid, prompt.clone());
        let current = self
            .running
            .get(&key)
            .is_some_and(|(_, running)| *running == generation);
        if let Some(round) = self.rounds.get_mut(&key).filter(|_| current) {
            round.change_ended(now);
        }
    }

    /// Starts the destructive reset of ADR-0003 on a prompt the caller opened: for its own user,
    /// after polkit says yes, or, for root, for the prompt's user without polkit
    /// (`reset_needs_polkit_or_root`, ADR-0027 point 5).
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid or connection name, for a prompt that is not the
    /// caller's or has no subject, and for another user's subject unless the caller is root (one
    /// text for all); [`ApiError::InvalidArgument`] for a malformed id;
    /// [`ApiError::LimitReached`] while a job of this prompt runs.
    pub fn begin_reset(&mut self, caller: Caller, prompt_id: &str) -> Result<ResetStart, ApiError> {
        let result = self.begin_confirmed(&caller, prompt_id, Confirmed::Reset);
        self.audited(&caller, result)
    }

    /// Starts ending the PIN lock of the prompt's user before its time, on a prompt as for [`Api::begin_reset`]
    /// (ADR-0027, amendment of 2026-12-27, second part; `ending_a_pin_lock_needs_the_account_password`). What makes it
    /// impossible is said before anybody is asked for a password.
    ///
    /// # Errors
    ///
    /// As [`Api::begin_reset`]; besides, [`ApiError::InvalidArgument`] when the PIN is neither locked nor paused,
    /// [`ApiError::LimitReached`] when nothing is left that the password could end: a lock was ended early before and
    /// no right PIN came since, or `pause` was and the TPM's count has not been below half since (neither for root), or
    /// the TPM is one try before its limit; and [`ApiError::Unavailable`] without a counter of wrong PINs that can be
    /// trusted.
    pub fn begin_end_pin_lock(
        &mut self,
        caller: Caller,
        prompt_id: &str,
        pause: Pause,
    ) -> Result<ResetStart, ApiError> {
        let result = self.begin_confirmed(&caller, prompt_id, Confirmed::PinLockEnd(pause));
        self.audited(&caller, result)
    }

    /// The work of [`Api::begin_reset`] and [`Api::begin_end_pin_lock`], without the audit record.
    fn begin_confirmed(
        &mut self,
        caller: &Caller,
        prompt_id: &str,
        what: Confirmed,
    ) -> Result<ResetStart, ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let prompt = parse_prompt(prompt_id)?;
        let peer = Peer(caller.peer.ok_or(ApiError::Denied)?.as_str().to_string());
        let subject = self
            .store
            .subject_of(uid, &prompt, Some(&peer))?
            .ok_or(ApiError::Denied)?;
        if subject != uid && uid != 0 {
            return Err(ApiError::Denied);
        }
        if self.running.contains_key(&(uid, prompt.clone())) {
            return Err(ApiError::LimitReached);
        }
        let action = match what {
            Confirmed::Reset => Action::Reset,
            Confirmed::PinLockEnd(pause) => {
                let lock = self.pin_lock.as_ref().ok_or(ApiError::Unavailable)?;
                match lock.early_end(subject, (self.clock)(), pause, uid != 0) {
                    Ok(EarlyEnd::Possible) => {}
                    Ok(EarlyEnd::NotLocked) => return Err(ApiError::InvalidArgument),
                    Ok(EarlyEnd::UsedUp) => return Err(ApiError::LimitReached),
                    Err(_) => return Err(ApiError::Unavailable),
                }
                if lock.pause_can_be_ended(subject, pause, uid != 0) {
                    Action::PinPauseEnd
                } else {
                    Action::PinLockEnd
                }
            }
        };
        self.require_room_for_a_job(uid, subject)?;
        let stop = Cancel::default();
        let generation = self.register_job(uid, &prompt, subject, &stop, action);
        Ok(ResetStart {
            opener_uid: uid,
            prompt,
            subject,
            needs_polkit: uid != 0,
            waits: self.password_waits.clone(),
            stop,
            generation,
        })
    }

    /// Starts the settings page's face test on a prompt the caller opened for itself: one
    /// recognition attempt for the caller's own face, which signs nobody in, so it needs no PIN.
    /// Nobody, root included, tests another user's face (`a_face_test_signs_nobody_in`,
    /// ADR-0027 point 3).
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid or connection name, and for a prompt that is not
    /// the caller's or is for another user; [`ApiError::InvalidArgument`] for a malformed id;
    /// [`ApiError::LimitReached`] while a job of this prompt runs.
    pub fn begin_face_test(
        &mut self,
        caller: Caller,
        prompt_id: &str,
    ) -> Result<FaceTestStart, ApiError> {
        self.begin_test(caller, prompt_id, Action::FaceTest)
    }

    /// Starts `action`, a test of the caller's own face or fingers, as [`Api::begin_face_test`] describes
    /// (`a_finger_test_signs_nobody_in`).
    ///
    /// # Errors
    ///
    /// As [`Api::begin_face_test`].
    pub fn begin_test(
        &mut self,
        caller: Caller,
        prompt_id: &str,
        action: Action,
    ) -> Result<FaceTestStart, ApiError> {
        let result = self.begin_test_unaudited(&caller, prompt_id, action);
        self.audited(&caller, result)
    }

    /// The work of [`Api::begin_test`], without the audit record.
    fn begin_test_unaudited(
        &mut self,
        caller: &Caller,
        prompt_id: &str,
        action: Action,
    ) -> Result<FaceTestStart, ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let prompt = parse_prompt(prompt_id)?;
        let peer = Peer(caller.peer.ok_or(ApiError::Denied)?.as_str().to_string());
        let subject = self
            .store
            .subject_of(uid, &prompt, Some(&peer))?
            .ok_or(ApiError::Denied)?;
        if subject != uid {
            return Err(ApiError::Denied);
        }
        if self.running.contains_key(&(uid, prompt.clone())) {
            return Err(ApiError::LimitReached);
        }
        self.require_room_for_a_job(uid, subject)?;
        let stop = Cancel::default();
        let generation = self.register_job(uid, &prompt, subject, &stop, action);
        Ok(FaceTestStart {
            opener_uid: uid,
            prompt,
            stop,
            generation,
        })
    }

    /// Applies a report of the orchestrator to the prompt that `uid` opened, as the Agent and not
    /// as a caller, and returns the signals to send. A prompt that is gone changes nothing and
    /// gives no signals. The end of the authentication (`Update::Result`) frees the prompt for
    /// the next call of [`Api::begin_authentication`].
    pub fn agent_report(
        &mut self,
        uid: u32,
        prompt: &PromptId,
        update: Update,
    ) -> Vec<Notification> {
        let signal = match &update {
            Update::Methods(_) => "MethodsAvailable",
            Update::Active(_) => "ActiveMethods",
            Update::State(_) => "State",
            Update::Result(_) => "Result",
            Update::Progress(..) => "EnrolProgress",
            Update::MethodEnded(..) => "MethodEnded",
        };
        let wire = wire_values(&update);
        let ended = match &update {
            Update::Result(outcome) => Some(outcome.result),
            _ => None,
        };
        let peers = self.store.report(uid, prompt, update).unwrap_or_default();
        if let Some(result) = ended {
            let key = (uid, prompt.clone());
            self.running.remove(&key);
            let subject = self.running_subject.remove(&key);
            // The end of a job that ran is recorded with what it did and for whom
            // (`a_finished_sign_in_is_audited_with_its_result_and_user`, R-12, #354).
            if let Some(action) = self.running_action.remove(&key) {
                self.audit
                    .record(Event::job_ended(subject.unwrap_or(uid), action, result));
            }
        }
        peers
            .into_iter()
            .map(|peer| Notification {
                peer,
                signal,
                prompt_id: prompt.as_str().to_string(),
                values: wire.clone(),
            })
            .collect()
    }

    /// Applies a report of the job with `generation` to the prompt that `uid` opened, only while
    /// that job is the prompt's current one. A job that was stopped because its prompt closed or
    /// was opened again reports into nothing: its `Result`, even a `success`, never lands on the
    /// prompt that took its id, and its end only frees its place in the budget
    /// (`a_result_of_a_closed_prompts_job_does_not_land_on_a_prompt_opened_later`, R-21, #363).
    pub fn job_report(
        &mut self,
        uid: u32,
        prompt: &PromptId,
        generation: u64,
        update: Update,
    ) -> Vec<Notification> {
        let current = self
            .running
            .get(&(uid, prompt.clone()))
            .is_some_and(|(_, running)| *running == generation);
        if current {
            return self.agent_report(uid, prompt, update);
        }
        if matches!(update, Update::Result(_)) {
            self.retiring.remove(&generation);
        }
        Vec::new()
    }

    /// Records that a job is running for the prompt and returns its generation.
    fn register_job(
        &mut self,
        uid: u32,
        prompt: &PromptId,
        subject: u32,
        stop: &Cancel,
        action: Action,
    ) -> u64 {
        let generation = self.next_generation;
        self.next_generation += 1;
        self.running
            .insert((uid, prompt.clone()), (stop.clone(), generation));
        self.running_subject.insert((uid, prompt.clone()), subject);
        self.running_action.insert((uid, prompt.clone()), action);
        generation
    }

    /// Says what the running job of the prompt does, when it is not what the call that started it
    /// stands for (an enrolment starts like a PIN change). The end of the job is audited by it.
    pub fn set_job_action(&mut self, uid: u32, prompt: &PromptId, action: Action) {
        if let Some(slot) = self.running_action.get_mut(&(uid, prompt.clone())) {
            *slot = action;
        }
    }

    /// Stops the job of a prompt and stops counting it as the prompt's job: it keeps its place in
    /// the budget until it reports its end ([`Api::job_report`]).
    fn retire_job(&mut self, uid: u32, prompt: &PromptId) {
        let key = (uid, prompt.clone());
        self.passkey_lists.remove(&key);
        self.rounds.remove(&key);
        if let Some((stop, generation)) = self.running.remove(&key) {
            stop.cancel();
            let subject = self.running_subject.remove(&key).unwrap_or(uid);
            self.running_action.remove(&key);
            self.retiring.insert(generation, (uid, subject));
        }
    }

    /// Stops the authentication of every prompt that no longer exists: it was closed, its opener
    /// left, or it was idle too long. The orchestrator then ends with the result `cancelled`, and
    /// the job no longer belongs to any prompt.
    fn stop_orphans(&mut self) {
        let store = &self.store;
        let orphans: Vec<(u32, PromptId)> = self
            .running
            .keys()
            .filter(|(uid, prompt)| !store_has(store, *uid, prompt))
            .cloned()
            .collect();
        for (uid, prompt) in orphans {
            self.retire_job(uid, &prompt);
        }
        let (now, locks) = (self.now, self.locks.count());
        self.passkey_lists.retain(|(uid, prompt), list| {
            list.is_open(now, locks) && store_has(&self.store, *uid, prompt)
        });
        // A round that has closed is kept until its prompt goes, so that a late change is refused at once.
        self.rounds
            .retain(|(uid, prompt), _| store_has(&self.store, *uid, prompt));
    }

    /// Announces a PIN (`ExpectPin`, ADR-0021 amendment 2026-11-18): the connection that opened
    /// the prompt `prompt_id` is about to send one PIN on `socket`, for the user the prompt is
    /// for. `process` is the caller's process id as the bus reports it. The Agent then accepts
    /// one PIN from a connection of the same user and process, within 30 seconds
    /// (`an_expected_process_may_send_one_pin`).
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid, a connection name or a process id, for a
    /// prompt that is not the caller's or was opened by another connection, and for a prompt
    /// with no subject (one text for all, so nothing is told about other users' prompts);
    /// [`ApiError::InvalidArgument`] for a malformed id; [`ApiError::LimitReached`] when 64
    /// callers already wait; [`ApiError::Unavailable`] without a PIN socket.
    pub fn expect_pin(
        &self,
        caller: Caller,
        process: Option<u32>,
        prompt_id: &str,
        socket: Option<&PinSocket>,
    ) -> Result<(), ApiError> {
        let result = self.expect_pin_unaudited(&caller, process, prompt_id, socket);
        self.audited(&caller, result)
    }

    /// The work of [`Api::expect_pin`], without the audit record.
    fn expect_pin_unaudited(
        &self,
        caller: &Caller,
        process: Option<u32>,
        prompt_id: &str,
        socket: Option<&PinSocket>,
    ) -> Result<(), ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let prompt = parse_prompt(prompt_id)?;
        let socket = socket.ok_or(ApiError::Unavailable)?;
        let peer = Peer(caller.peer.ok_or(ApiError::Denied)?.as_str().to_string());
        let subject = self
            .store
            .subject_of(uid, &prompt, Some(&peer))?
            .ok_or(ApiError::Denied)?;
        let pid = process.ok_or(ApiError::Denied)?;
        socket
            .expect(
                Process { uid, pid },
                subject,
                PinTarget {
                    opener: uid,
                    prompt,
                },
            )
            .map_err(|_| ApiError::LimitReached)
    }

    /// The change of the caller that waits on the prompt `prompt_id` and may be asked about in the prompt
    /// window (`AskForPin`; ADR-0034, amendment of 2026-12-29): its person, its prompt and the code of what
    /// the PIN is for, which follows from the change and never from the caller
    /// (`the_window_is_told_the_reason_by_the_agent`). Whether the change still waits for the PIN is the desk's
    /// to say.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid or connection name, and for a prompt that the caller did not
    /// open for itself; [`ApiError::InvalidArgument`] for a malformed id, and when nothing with a reason runs
    /// on the prompt (`a_change_without_a_reason_is_not_asked_about_in_the_window`).
    pub(crate) fn pin_question(
        &self,
        caller: &Caller,
        prompt_id: &str,
    ) -> Result<(u32, PinTarget, &'static str), ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let prompt = parse_prompt(prompt_id)?;
        let peer = caller.peer.as_ref().ok_or(ApiError::Denied)?;
        let peer = Peer(peer.as_str().to_string());
        let subject = self
            .store
            .subject_of(uid, &prompt, Some(&peer))?
            .ok_or(ApiError::Denied)?;
        if subject != uid {
            return Err(ApiError::Denied);
        }
        let key = (uid, prompt);
        let reason = self
            .running_action
            .get(&key)
            .and_then(|action| action.pin_reason())
            .ok_or(ApiError::InvalidArgument)?;
        let (opener, prompt) = key;
        Ok((uid, PinTarget { opener, prompt }, reason))
    }

    /// Whether the caller has a PIN, and when it was set or last changed, in seconds since the
    /// Unix epoch (`0` without a PIN). The answer is only ever the caller's own: there is no
    /// argument (`pin_state_says_whether_the_callers_pin_is_set`, `pin_state_is_only_the_callers_own`,
    /// ADR-0027, point 1).
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid; [`ApiError::Unavailable`] when the Agent has no
    /// way to read PIN records; [`ApiError::Damaged`] for a record that cannot be read.
    pub fn get_pin_state(&self, caller: Caller) -> Result<(bool, u64), ApiError> {
        use crate::methods::pin::PinRecordState;
        let result = caller.uid.ok_or(ApiError::Denied).and_then(|uid| {
            match self
                .key_probe
                .as_ref()
                .ok_or(ApiError::Unavailable)?
                .pin_record(uid)
            {
                PinRecordState::Absent => Ok((false, 0)),
                PinRecordState::Set(changed_at) => Ok((true, changed_at)),
                PinRecordState::Damaged => Err(ApiError::Damaged),
            }
        });
        self.audited(&caller, result)
    }

    /// The caller's notification told them about their wrong PINs (ADR-0024, amendment of 2026-12-29).
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid; [`ApiError::Unavailable`] without a counter of wrong PINs;
    /// [`ApiError::Damaged`] when it cannot be trusted.
    pub fn wrong_pins_told(&self, caller: &Caller) -> Result<(), ApiError> {
        self.own_wrong_pins(
            caller,
            crate::pinlock::service::PinLockService::wrong_pins_told,
        )
    }

    /// The caller has seen their wrong PINs on the settings page; the Agent forgets them.
    ///
    /// # Errors
    ///
    /// As [`Api::wrong_pins_told`].
    pub fn wrong_pins_seen(&self, caller: &Caller) -> Result<(), ApiError> {
        self.own_wrong_pins(
            caller,
            crate::pinlock::service::PinLockService::wrong_pins_seen,
        )
    }

    /// Does `change` to the wrong PINs of the caller, and of nobody else: there is no argument that names a person
    /// (`nobody_else_learns_of_wrong_pins`).
    fn own_wrong_pins(
        &self,
        caller: &Caller,
        change: fn(
            &crate::pinlock::service::PinLockService,
            u32,
        ) -> Result<(), crate::pinlock::PinLockError>,
    ) -> Result<(), ApiError> {
        let result = caller.uid.ok_or(ApiError::Denied).and_then(|uid| {
            let lock = self.pin_lock.as_ref().ok_or(ApiError::Unavailable)?;
            change(lock, uid).map_err(|_| ApiError::Damaged)
        });
        self.audited(caller, result)
    }

    /// The websites (relying party ids) for which the caller has a passkey in the TPM that `index`
    /// records, sorted, each once and by name alone. Only ever the caller's own: there is no
    /// argument (`the_passkey_websites_are_only_the_callers_own`, ADR-0027, amendment of
    /// 2026-12-22). A passkey the website did not ask to be remembered leaves no record, so it is
    /// not in the list.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid; [`ApiError::Unavailable`] when the Agent keeps no
    /// index; [`ApiError::Damaged`] for an index that cannot be trusted, never an empty list.
    pub fn list_passkey_websites(
        &self,
        caller: Caller,
        index: Option<&CredentialIndex>,
    ) -> Result<Vec<String>, ApiError> {
        let result = caller.uid.ok_or(ApiError::Denied).and_then(|uid| {
            index
                .ok_or(ApiError::Unavailable)?
                .tpm_rp_ids(uid)
                .map_err(|_| ApiError::Damaged)
        });
        self.audited(&caller, result)
    }

    /// Opens the list of passkeys `handles` for the prompt of the job `generation`, whose PIN was right.
    /// `false` when that job is no longer the prompt's current one: it was closed or opened again, and the
    /// list is for nobody then.
    pub fn open_passkey_list(
        &mut self,
        uid: u32,
        prompt: &PromptId,
        generation: u64,
        handles: Vec<[u8; 16]>,
    ) -> bool {
        let key = (uid, prompt.clone());
        let current = self
            .running
            .get(&key)
            .is_some_and(|(_, running)| *running == generation);
        if current {
            let list = OpenList::new(self.now, self.locks.count(), handles);
            self.passkey_lists.insert(key, list);
        }
        current
    }

    /// The user and the numbered passkeys of the list that is open for the caller's prompt
    /// (`the_passkey_list_is_only_for_the_connection_that_opened_it`).
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] when no list is open there for this caller, whatever the reason, and
    /// [`ApiError::InvalidArgument`] for a malformed id.
    pub fn passkey_list(&self, caller: Caller, prompt_id: &str) -> Result<Numbered, ApiError> {
        let result = self.passkey_list_unaudited(&caller, prompt_id);
        self.audited(&caller, result)
    }

    /// The work of [`Api::passkey_list`], without the audit record.
    fn passkey_list_unaudited(
        &self,
        caller: &Caller,
        prompt_id: &str,
    ) -> Result<Numbered, ApiError> {
        let prompt = parse_prompt(prompt_id)?;
        let subject = self
            .prompt_subject(caller, prompt_id)
            .ok_or(ApiError::Denied)?;
        self.passkey_lists
            .get(&(subject, prompt))
            .filter(|list| list.is_open(self.now, self.locks.count()))
            .map(|list| (subject, list.numbered()))
            .ok_or(ApiError::Denied)
    }

    /// The conditions that affect the caller, each as `(code, severity, sentence)`: its own
    /// policy layer and the faults of the machine that change what it can do. A fault is a
    /// condition, never an error. The list names no file, no path and no other user
    /// (`status_never_carries_a_file_name`, `status_is_scoped_to_the_caller`); ADR-0024.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid;
    /// [`ApiError::Unavailable`] if the user policy store is not configured.
    pub fn get_status(&self, caller: Caller) -> Result<Vec<(String, String, String)>, ApiError> {
        self.get_status_with(caller, KeyAnswer::Ask)
    }

    /// [`Api::get_status`] with `key` saying how to learn whether the caller's key loads.
    ///
    /// # Errors
    ///
    /// As [`Api::get_status`].
    pub fn get_status_with(
        &self,
        caller: Caller,
        key: KeyAnswer,
    ) -> Result<Vec<(String, String, String)>, ApiError> {
        let result = self.status_unaudited(&caller, key).map(|conditions| {
            conditions
                .into_iter()
                .map(|c| (c.code, c.severity.as_wire().to_string(), c.sentence))
                .collect()
        });
        self.audited(&caller, result)
    }

    /// The same conditions with the detail the loader gives, which names a file. Only root may
    /// ask; anyone else is refused as for any request that is not theirs (ADR-0024, point 6).
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] unless the caller's uid is 0;
    /// [`ApiError::Unavailable`] if the user policy store is not configured.
    pub fn get_status_details(
        &self,
        caller: Caller,
    ) -> Result<Vec<(String, String, String, String)>, ApiError> {
        self.get_status_details_with(caller, KeyAnswer::Ask)
    }

    /// [`Api::get_status_details`] with `key` saying how to learn whether the caller's key loads.
    ///
    /// # Errors
    ///
    /// As [`Api::get_status_details`].
    pub fn get_status_details_with(
        &self,
        caller: Caller,
        key: KeyAnswer,
    ) -> Result<Vec<(String, String, String, String)>, ApiError> {
        let result = if caller.uid == Some(0) {
            self.status_unaudited(&caller, key).map(|conditions| {
                conditions
                    .into_iter()
                    .map(|c| {
                        (
                            c.code,
                            c.severity.as_wire().to_string(),
                            c.sentence,
                            c.detail.unwrap_or_default(),
                        )
                    })
                    .collect()
            })
        } else {
            Err(ApiError::Denied)
        };
        self.audited(&caller, result)
    }

    /// The conditions of the user of a sign-in prompt, each as `(code, severity, sentence)`, for
    /// the program that opened the prompt (`GetPromptStatus`, ADR-0024 amendment of 2026-11-21).
    /// Before the prompt's result is a success, only what explains why Linux Hello may fail to
    /// sign the person in: `policy-pin-only`, `context-unsatisfiable` for `context` alone,
    /// `pin-locked`, `pin-lock-damaged`, `pin-paused`, `pin-pause-near` and `tpm-cleared`; after a success also `pin-expires-soon` and
    /// `pin-expired` (`prompt_status_before_sign_in_says_only_why_it_may_fail`,
    /// `prompt_status_tells_the_expiry_only_after_success`).
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid or connection name, for a prompt that is not the
    /// caller's, one that does not exist and one with no subject (one text for all,
    /// `prompt_status_is_only_for_the_prompts_opener`); [`ApiError::InvalidArgument`] for a
    /// malformed id or a context that is not one of the four; [`ApiError::Unavailable`] without a
    /// policy store.
    pub fn get_prompt_status(
        &self,
        caller: Caller,
        prompt_id: &str,
        context: &str,
    ) -> Result<Vec<(String, String, String)>, ApiError> {
        self.get_prompt_status_with(caller, prompt_id, context, KeyAnswer::Ask)
    }

    /// [`Api::get_prompt_status`] with `key` saying how to learn whether the prompt's user's key
    /// loads.
    ///
    /// # Errors
    ///
    /// As [`Api::get_prompt_status`].
    pub fn get_prompt_status_with(
        &self,
        caller: Caller,
        prompt_id: &str,
        context: &str,
        key: KeyAnswer,
    ) -> Result<Vec<(String, String, String)>, ApiError> {
        self.get_prompt_status_after_start(caller, prompt_id, context, key, None)
    }

    /// [`Api::get_prompt_status_with`] with what the TPM said to whether the PIN of the prompt's user was
    /// typed since the machine started; `None` when it did not say. Before the sign-in a no is told as
    /// `pin-first` (ADR-0024, second amendment of 2026-12-28).
    ///
    /// # Errors
    ///
    /// As [`Api::get_prompt_status`].
    pub fn get_prompt_status_after_start(
        &self,
        caller: Caller,
        prompt_id: &str,
        context: &str,
        key: KeyAnswer,
        pin_typed: Option<bool>,
    ) -> Result<Vec<(String, String, String)>, ApiError> {
        let result = self.prompt_status_unaudited(&caller, prompt_id, context, key, pin_typed);
        self.audited(&caller, result)
    }

    /// Whether a finger or the face would count for `uid` in `context` by the policy, and a PIN is set
    /// that `items` do not say is out of use: only then the person is told to type the PIN first
    /// (`pin_first_is_said_only_where_a_finger_or_a_face_would_count`,
    /// `pin_first_is_not_said_for_a_locked_pin`).
    fn pin_first_helps(&self, uid: u32, context: &str, items: &[StatusItem]) -> bool {
        use linuxhello_dbus::status::{
            split_code, PIN_LOCKED, PIN_LOCK_DAMAGED, PIN_PAUSED, TPM_CLEARED,
        };
        let out_of_use = [PIN_LOCKED, PIN_LOCK_DAMAGED, PIN_PAUSED, TPM_CLEARED];
        let sensors = [
            AuthMethod::Fingerprint.as_wire(),
            AuthMethod::Face.as_wire(),
        ];
        let has_pin = self
            .key_probe
            .as_ref()
            .is_some_and(|probe| probe.pin_changed_at(uid).is_some());
        has_pin
            && !items
                .iter()
                .any(|item| out_of_use.contains(&split_code(&item.code).0))
            && self.policy_of(uid).is_ok_and(|policy| {
                policy
                    .methods_for(context)
                    .methods
                    .iter()
                    .any(|method| sensors.contains(&&**method))
            })
    }

    /// The user of prompt `prompt_id`, when `caller` may ask for its status: the user whose key a
    /// prompt status call asks about. `None` for any refusal, which the call itself then gives.
    pub fn prompt_subject(&self, caller: &Caller, prompt_id: &str) -> Option<u32> {
        let uid = caller.uid?;
        let prompt = parse_prompt(prompt_id).ok()?;
        let peer = Peer(caller.peer?.as_str().to_string());
        self.store.subject_of(uid, &prompt, Some(&peer)).ok()?
    }

    /// The key probe, for a caller that asks it outside the Agent's state lock.
    pub fn key_probe(&self) -> Option<Arc<dyn KeyProbe>> {
        self.key_probe.clone()
    }

    /// The work of [`Api::get_prompt_status`], without the audit record.
    fn prompt_status_unaudited(
        &self,
        caller: &Caller,
        prompt_id: &str,
        context: &str,
        key: KeyAnswer,
        pin_typed: Option<bool>,
    ) -> Result<Vec<(String, String, String)>, ApiError> {
        use linuxhello_dbus::status::{
            context_unsatisfiable_on_the_bus, split_code, Severity, PIN_EXPIRED, PIN_EXPIRES_SOON,
            PIN_FIRST, PIN_FIRST_SENTENCE, PIN_LOCKED, PIN_LOCK_DAMAGED, PIN_PAUSED,
            PIN_PAUSE_NEAR, POLICY_PIN_ONLY, TPM_CLEARED,
        };
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let prompt = parse_prompt(prompt_id)?;
        if !linuxhello_dbus::status::CONTEXTS.contains(&context) {
            return Err(ApiError::InvalidArgument);
        }
        let peer = Peer(caller.peer.ok_or(ApiError::Denied)?.as_str().to_string());
        let subject = self
            .store
            .subject_of(uid, &prompt, Some(&peer))?
            .ok_or(ApiError::Denied)?;
        let signed_in = self.store.get(uid, &prompt).is_ok_and(|snapshot| {
            snapshot.result.map(|outcome| outcome.result) == Some(PromptResult::Success)
        });
        let this_context = context_unsatisfiable_on_the_bus(context).0;
        let shown = |code: &str| {
            [
                POLICY_PIN_ONLY,
                PIN_LOCKED,
                PIN_LOCK_DAMAGED,
                PIN_FIRST,
                TPM_CLEARED,
            ]
            .contains(&code)
                || code == this_context
                || [PIN_PAUSED, PIN_PAUSE_NEAR].contains(&split_code(code).0)
                || (signed_in && [PIN_EXPIRES_SOON, PIN_EXPIRED].contains(&split_code(code).0))
        };
        let mut items = self.status_items(subject, key)?;
        if pin_typed == Some(false) && !signed_in && self.pin_first_helps(subject, context, &items)
        {
            items.push(StatusItem {
                code: PIN_FIRST.to_string(),
                severity: Severity::Info,
                sentence: PIN_FIRST_SENTENCE.to_string(),
                detail: None,
            });
        }
        Ok(items
            .into_iter()
            .filter(|item| shown(&item.code))
            .map(|c| (c.code, c.severity.as_wire().to_string(), c.sentence))
            .collect())
    }

    /// The work of [`Api::get_status`], with the detail kept.
    fn status_unaudited(
        &self,
        caller: &Caller,
        key: KeyAnswer,
    ) -> Result<Vec<StatusItem>, ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        self.status_items(uid, key)
    }

    /// What the TPM's count of wrong tries means for every PIN on this computer: paused, or close to it
    /// when fewer tries are left than one person is allowed before their own lock (ADR-0024, amendment of
    /// 2026-12-28). The TPM counts for all together, so it is the same for everybody, but for whoever ended the
    /// pause with the account password: they hear nothing while they have tries left, and that the password ends it
    /// is said only to a person who may still do it (`the_status_says_who_can_end_a_pause`).
    fn pause_item(&self, uid: u32, limits: &TpmLimits) -> Option<StatusItem> {
        use linuxhello_dbus::status::{
            pin_pause_near_code, pin_pause_near_sentence, pin_paused_code, pin_paused_sentence,
            Severity,
        };
        let lock = self.pin_lock.as_ref();
        let ended = lock.is_some_and(|lock| lock.pause_ended(uid));
        let can_end = lock.is_some_and(|lock| lock.pause_can_be_ended(uid, pause_of(limits), true));
        let (code, sentence) = match (paused_for(limits, ended), limits.tries_before_pause()) {
            (Some(seconds), _) => (
                pin_paused_code(seconds.into()),
                pin_paused_sentence(seconds.into(), can_end),
            ),
            (None, Some(left)) if left < lock?.allowed_tries()? => {
                (pin_pause_near_code(left), pin_pause_near_sentence(left))
            }
            _ => return None,
        };
        Some(StatusItem {
            code,
            severity: Severity::Warning,
            sentence,
            detail: None,
        })
    }

    /// Every condition that affects user `uid`, with the detail kept.
    fn status_items(&self, uid: u32, key: KeyAnswer) -> Result<Vec<StatusItem>, ApiError> {
        use crate::methods::pin::PinRecordState;
        use crate::pinrecord::Expiry;
        use linuxhello_dbus::status::{
            context_unsatisfiable_on_the_bus, pin_expires_soon_code, pin_expires_soon_sentence,
            pin_locked_sentence, software_tpm_sentence, tpm_limit_low_sentence, wrong_pins_code,
            wrong_pins_sentence, Severity, PIN_EXPIRED, PIN_EXPIRED_SENTENCE, PIN_LOCKED,
            PIN_LOCK_DAMAGED, PIN_LOCK_DAMAGED_SENTENCE, POLICY_PIN_ONLY, POLICY_PIN_ONLY_SENTENCE,
            SOFTWARE_TPM, TPM_CLEARED, TPM_CLEARED_SENTENCE, TPM_LIMIT_LOW,
        };
        let policy = self.policy_of(uid)?;
        let (layer, reason) = match &policy {
            Policy::Effective(effective) => (&effective.layer, None),
            Policy::PinOnly(pin) => (&pin.layer, Some(pin.reason.clone())),
        };
        let mut items = Vec::new();
        if let Some(reason) = reason {
            items.push(StatusItem {
                code: POLICY_PIN_ONLY.to_string(),
                severity: Severity::Severe,
                sentence: POLICY_PIN_ONLY_SENTENCE.to_string(),
                detail: Some(reason),
            });
        }
        let mut contexts: Vec<&String> = layer.context.keys().collect();
        contexts.sort();
        for context in contexts {
            if policy.methods_for(context).unsatisfiable {
                let (code, sentence) = context_unsatisfiable_on_the_bus(context);
                items.push(StatusItem {
                    code,
                    severity: Severity::Severe,
                    sentence,
                    detail: Some(format!("the context {context}")),
                });
            }
        }
        let probe = self.key_probe.as_ref();
        let (key_loads, limits, software) = match key {
            KeyAnswer::Ask => (
                probe.and_then(|probe| probe.key_loads(uid)),
                probe.and_then(|probe| probe.tpm_limits()),
                probe.and_then(|probe| probe.software_tpm()),
            ),
            KeyAnswer::Known {
                loads,
                limits,
                software,
            } => (loads, limits, software),
        };
        // `None`, "nobody can tell", claims nothing; a new PIN is refused then all the same.
        if software == Some(true) && policy.hardware_tpm_required() {
            let has_pin =
                probe.is_some_and(|probe| probe.pin_record(uid) != PinRecordState::Absent);
            items.push(StatusItem {
                code: SOFTWARE_TPM.to_string(),
                severity: Severity::Warning,
                sentence: software_tpm_sentence(has_pin).to_string(),
                detail: None,
            });
        }
        if key_loads == Some(false) {
            items.push(StatusItem {
                code: TPM_CLEARED.to_string(),
                severity: Severity::Severe,
                sentence: TPM_CLEARED_SENTENCE.to_string(),
                detail: None,
            });
        }
        if let Some(cap) = self.pin_lock.as_ref().and_then(|lock| lock.tpm_cap()) {
            items.push(StatusItem {
                code: TPM_LIMIT_LOW.to_string(),
                severity: Severity::Warning,
                sentence: tpm_limit_low_sentence(cap.tpm_tries, cap.allowed),
                detail: None,
            });
        }
        if let Some(lock) = &self.pin_lock {
            match lock.status_of(uid, (self.clock)()) {
                LockStatus::Unlocked => {}
                LockStatus::LockedFor(seconds) => items.push(StatusItem {
                    code: PIN_LOCKED.to_string(),
                    severity: Severity::Warning,
                    sentence: pin_locked_sentence(seconds),
                    detail: None,
                }),
                LockStatus::Untrusted => items.push(StatusItem {
                    code: PIN_LOCK_DAMAGED.to_string(),
                    severity: Severity::Severe,
                    sentence: PIN_LOCK_DAMAGED_SENTENCE.to_string(),
                    detail: Some("the lockout file cannot be trusted".to_string()),
                }),
            }
        }
        // Not among the codes that a sign-in screen gets (`the_sign_in_screens_say_nothing_of_wrong_pins`).
        if let Some(wrong) = self
            .pin_lock
            .as_ref()
            .and_then(|lock| lock.wrong_pins(uid, (self.clock)()))
        {
            items.push(StatusItem {
                code: wrong_pins_code(wrong.number, wrong.first, wrong.last),
                severity: if wrong.untold() {
                    Severity::Warning
                } else {
                    Severity::Info
                },
                sentence: wrong_pins_sentence(wrong.number),
                detail: None,
            });
        }
        let changed_at = probe.and_then(|probe| probe.pin_changed_at(uid));
        // Only a person who has a PIN hears that every PIN is paused
        // (`the_pause_names_no_user`).
        if let (Some(_), Some(limits)) = (changed_at, limits) {
            items.extend(self.pause_item(uid, &limits));
        }
        // The PIN's expiry: a warning only, the PIN keeps working (ADR-0021, amendment of
        // 2026-11-21, points 1 and 6; `status_says_a_pin_expires_soon_from_fourteen_days_before`).
        if let Some(changed_at) = changed_at {
            let days = policy.pin_rules().expiry_days;
            match crate::pinrecord::expiry(changed_at, (self.clock)(), days) {
                Expiry::Current => {}
                Expiry::ExpiresSoon { days_left } => items.push(StatusItem {
                    code: pin_expires_soon_code(days_left),
                    severity: Severity::Warning,
                    sentence: pin_expires_soon_sentence(days_left),
                    detail: None,
                }),
                Expiry::Expired => items.push(StatusItem {
                    code: PIN_EXPIRED.to_string(),
                    severity: Severity::Warning,
                    sentence: PIN_EXPIRED_SENTENCE.to_string(),
                    detail: None,
                }),
            }
        }
        Ok(items)
    }

    /// The policy that applies to the caller, as TOML text with one `path = value` line per key,
    /// and the paths an administrator manages (`GetEffectivePolicy`, ADR-0014 amendment
    /// 2026-11-17, point 3). It shows values only: no file name, no admin layer as such, and
    /// nothing of any other user (`a_user_reads_only_its_own_effective_policy`).
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid;
    /// [`ApiError::Unavailable`] if the user policy store is not configured.
    pub fn get_effective_policy(&self, caller: Caller) -> Result<(String, Vec<String>), ApiError> {
        let result = self.effective_policy_unaudited(&caller);
        self.audited(&caller, result)
    }

    /// The work of [`Api::get_effective_policy`], without the audit record.
    fn effective_policy_unaudited(
        &self,
        caller: &Caller,
    ) -> Result<(String, Vec<String>), ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let view = self.policy_of(uid)?.effective();
        let mut text = String::new();
        let mut managed = Vec::new();
        for setting in view.settings {
            text.push_str(&format!("{} = {}\n", setting.path, setting.value));
            if setting.managed {
                managed.push(setting.path);
            }
        }
        Ok((text, managed))
    }

    /// The PIN rules that apply to the caller, for the PIN dialog: the shortest and longest
    /// length, and the character classes that are required and those that are disallowed
    /// (`GetPinRules`, ADR-0014 amendment 2026-11-17, point 3).
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid;
    /// [`ApiError::Unavailable`] if the user policy store is not configured.
    pub fn get_pin_rules(&self, caller: Caller) -> Result<PinRulesReply, ApiError> {
        let result = self.pin_rules_unaudited(&caller);
        self.audited(&caller, result)
    }

    /// The work of [`Api::get_pin_rules`], without the audit record.
    fn pin_rules_unaudited(&self, caller: &Caller) -> Result<PinRulesReply, ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let rules = self.policy_of(uid)?.pin_rules();
        let classes = [
            ("digits", &rules.digits),
            ("lowercase", &rules.lowercase),
            ("uppercase", &rules.uppercase),
            ("special", &rules.special),
        ];
        let named = |wanted: &str| {
            classes
                .iter()
                .filter(|(_, rule)| rule.as_str() == wanted)
                .map(|(name, _)| (*name).to_string())
                .collect::<Vec<_>>()
        };
        Ok(PinRulesReply {
            min_length: rules.min_length,
            max_length: rules.max_length,
            required: named("required"),
            disallowed: named("disallowed"),
        })
    }

    /// Replaces the caller's user policy with the provided TOML text.
    ///
    /// # Errors
    ///
    /// [`ApiError::Denied`] without a caller uid;
    /// [`ApiError::Unavailable`] if the user policy store is not configured;
    /// [`ApiError::InvalidPolicy`] with the parser's message if the text does not follow the
    /// schema; [`ApiError::InvalidArgument`] if it is too large or contradicts the admin layers.
    pub fn set_user_policy(&mut self, caller: Caller, text: &str) -> Result<(), ApiError> {
        let result = self.set_user_policy_unaudited(&caller, text);
        if let (Ok(()), Some(uid)) = (&result, caller.uid) {
            self.audit.record(if text.is_empty() {
                Event::user_policy_removed(uid)
            } else {
                Event::user_policy_set(uid)
            });
        }
        self.audited(&caller, result)
    }

    /// The work of [`Api::set_user_policy`], without the audit record.
    fn set_user_policy_unaudited(&mut self, caller: &Caller, text: &str) -> Result<(), ApiError> {
        let uid = caller.uid.ok_or(ApiError::Denied)?;
        let store = self.user_policies.as_ref().ok_or(ApiError::Unavailable)?;
        // A text the schema rejects is told apart from one the store refuses for another reason
        // (too large, contradicts the admin layers), so that the caller can see its own mistake.
        // The store parses the text again; both calls are the same function.
        if !text.is_empty() && text.len() <= MAX_POLICY_BYTES {
            parse_layer(text).map_err(ApiError::InvalidPolicy)?;
        }
        match store.set(uid, text) {
            // The layer is in place and reads back; a retry would write the same text.
            Ok(()) | Err(StoreError::Unsynced) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

/// Parses a prompt id given as text.
fn parse_prompt(prompt_id: &str) -> Result<PromptId, ApiError> {
    PromptId::parse(prompt_id).ok_or(ApiError::InvalidArgument)
}

/// Parses the values of a signal into the store's update for it.
fn parse_update(signal: &str, values: &[&str]) -> Result<Update, ApiError> {
    match (signal, values) {
        ("MethodsAvailable", values) => Ok(Update::Methods(parse_methods(values)?)),
        ("ActiveMethods", values) => Ok(Update::Active(parse_methods(values)?)),
        ("State", [value]) => PromptState::from_wire(value)
            .map(Update::State)
            .ok_or(ApiError::InvalidArgument),
        ("Result", [result]) => parse_outcome(result, "", "0"),
        ("Result", [result, reason]) => parse_outcome(result, reason, "0"),
        ("Result", [result, reason, seconds]) => parse_outcome(result, reason, seconds),
        _ => Err(ApiError::InvalidArgument),
    }
}

/// Parses a list of different methods, in the order given.
fn parse_methods(values: &[&str]) -> Result<Vec<AuthMethod>, ApiError> {
    let mut methods = Vec::new();
    for value in values {
        let method = AuthMethod::from_wire(value).ok_or(ApiError::InvalidArgument)?;
        if methods.contains(&method) {
            return Err(ApiError::InvalidArgument);
        }
        methods.push(method);
    }
    Ok(methods)
}

/// Parses the values of a `Result`: the result, its reason (empty for none) and the seconds to
/// wait. The seconds are nonzero only for a locked-out result.
fn parse_outcome(result: &str, reason: &str, seconds: &str) -> Result<Update, ApiError> {
    let result = PromptResult::from_wire(result).ok_or(ApiError::InvalidArgument)?;
    let reason = PromptReason::from_wire(reason).ok_or(ApiError::InvalidArgument)?;
    let retry_after: u32 = seconds.parse().map_err(|_| ApiError::InvalidArgument)?;
    if retry_after != 0 && result != PromptResult::LockedOut {
        return Err(ApiError::InvalidArgument);
    }
    Ok(Update::Result(Outcome {
        result,
        reason,
        retry_after,
    }))
}

/// The canonical wire strings of an update's values.
fn wire_values(update: &Update) -> Vec<String> {
    match update {
        Update::Methods(methods) => methods.iter().map(|m| m.as_wire().to_string()).collect(),
        Update::Active(active) => active.iter().map(|m| m.as_wire().to_string()).collect(),
        Update::State(state) => vec![state.as_wire().to_string()],
        Update::Result(outcome) => vec![
            outcome.result.as_wire().to_string(),
            outcome.reason.as_wire().to_string(),
            outcome.retry_after.to_string(),
        ],
        Update::MethodEnded(method, outcome, reason, retry_after) => vec![
            method.as_wire().to_string(),
            outcome.as_wire().to_string(),
            reason.as_wire().to_string(),
            retry_after.to_string(),
        ],
        Update::Progress(step, done, needed) => vec![
            step.as_wire().to_string(),
            done.to_string(),
            needed.to_string(),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::user_store::UserPolicyStore;
    use tempfile::TempDir;

    /// A valid prompt id as text, from a short name.
    fn pid(name: &str) -> String {
        PromptId::derive("test", name, "s1").as_str().to_string()
    }

    /// An ordinary caller.
    const USER: Caller = Caller {
        uid: Some(1000),
        peer: None,
    };

    /// An `Api` with a prompt opened by `USER` for itself.
    fn api_with_prompt(id: &str) -> Api {
        let mut api = Api::new(Config::new(vec![990]));
        api.open_prompt(USER, id, Some(1000)).unwrap();
        api
    }

    #[test]
    fn peer_left_removes_what_that_peer_opened_and_subscribed() {
        let mut api = Api::new(Config::new(vec![]));
        let (opened, shared) = (pid("opened"), pid("shared"));
        api.open_prompt_from(USER, ":1.1", &opened, Some(1000))
            .unwrap();
        api.open_prompt_from(USER, ":1.1", &shared, Some(1000))
            .unwrap();
        api.subscribe(USER, ":1.2", &shared).unwrap();
        // A subscriber leaving removes only its subscription.
        assert_eq!(api.peer_left(":1.2"), 1);
        let told = api
            .report_state(on_peer(1000, ":1.1"), &shared, "State", &["scanning"])
            .unwrap();
        assert!(told.is_empty());
        // The opener leaving removes both prompts.
        assert_eq!(api.peer_left(":1.1"), 2);
        assert_eq!(api.get_state(USER, &opened), Err(ApiError::Denied));
        assert_eq!(api.get_state(USER, &shared), Err(ApiError::Denied));
        // A name that never opened or subscribed changes nothing.
        assert_eq!(api.peer_left(":1.9"), 0);
    }

    #[test]
    fn a_prompt_is_opened_from_a_unique_bus_name_only() {
        let mut api = Api::new(Config::new(vec![]));
        for opener in ["org.example.Name", "", "1.1"] {
            assert_eq!(
                api.open_prompt_from(USER, opener, &pid("p1"), Some(1000)),
                Err(ApiError::InvalidArgument)
            );
        }
        assert_eq!(
            api.open_prompt_from(
                Caller {
                    uid: None,
                    peer: None
                },
                ":1.1",
                &pid("p1"),
                Some(1000)
            ),
            Err(ApiError::Denied)
        );
    }

    #[test]
    fn malformed_prompt_id_is_an_invalid_argument() {
        let mut api = Api::new(Config::new(vec![]));
        let long_upper = "A".repeat(64);
        for id in ["", "p1", long_upper.as_str()] {
            let bad = Err(ApiError::InvalidArgument);
            assert_eq!(api.open_prompt(USER, id, None), bad);
            assert_eq!(api.get_state(USER, id), Err(ApiError::InvalidArgument));
            assert_eq!(
                api.report_state(USER, id, "State", &["idle"]),
                Err(ApiError::InvalidArgument)
            );
            assert_eq!(api.subscribe(USER, ":1.1", id), bad);
            assert_eq!(api.close_prompt(USER, id), bad);
        }
    }

    #[test]
    fn unknown_signal_name_is_an_invalid_argument() {
        let id = pid("p1");
        let mut api = api_with_prompt(&id);
        for signal in ["Bogus", "state", ""] {
            assert_eq!(
                api.report_state(USER, &id, signal, &[]),
                Err(ApiError::InvalidArgument)
            );
        }
    }

    #[test]
    fn bad_wire_values_are_refused_before_the_store_changes() {
        let id = pid("p1");
        let mut api = api_with_prompt(&id);
        let fresh = api.get_state(USER, &id).unwrap();
        let bad: [(&str, &[&str]); 14] = [
            ("State", &["bogus"]),
            ("State", &[]),
            ("State", &["idle", "idle"]),
            ("Result", &["bogus"]),
            ("Result", &[]),
            ("Result", &["failure", "bogus"]),
            ("Result", &["failure", "", "soon"]),
            ("Result", &["failure", "", "5"]),
            ("Result", &["locked-out", "", "-1"]),
            ("Result", &["failure", "", "0", "extra"]),
            ("ActiveMethods", &["face", "FACE"]),
            ("ActiveMethods", &["face", "face"]),
            ("ActiveMethod", &["face"]),
            ("MethodsAvailable", &["face", "FACE"]),
        ];
        for (signal, values) in bad {
            assert_eq!(
                api.report_state(USER, &id, signal, values),
                Err(ApiError::InvalidArgument)
            );
        }
        assert_eq!(api.get_state(USER, &id).unwrap(), fresh);
    }

    #[test]
    fn notifications_carry_only_canonical_wire_strings() {
        let id = pid("p1");
        let mut api = api_with_prompt(&id);
        api.subscribe(USER, ":1.1", &id).unwrap();
        api.subscribe(USER, ":1.2", &id).unwrap();

        let told = api
            .report_state(USER, &id, "MethodsAvailable", &["face", "pin"])
            .unwrap();
        assert_eq!(told.len(), 2);
        assert_eq!(told[0].peer, Peer(":1.1".into()));
        assert_eq!(told[1].peer, Peer(":1.2".into()));
        for note in &told {
            assert_eq!(note.signal, "MethodsAvailable");
            assert_eq!(note.prompt_id, id);
            assert_eq!(note.values, vec!["face".to_string(), "pin".to_string()]);
        }

        let told = api.report_state(USER, &id, "ActiveMethods", &[]).unwrap();
        assert!(told[0].values.is_empty());
        let told = api
            .report_state(USER, &id, "ActiveMethods", &["face", "fingerprint"])
            .unwrap();
        assert_eq!(
            told[0].values,
            vec!["face".to_string(), "fingerprint".to_string()]
        );
        let told = api.report_state(USER, &id, "State", &["scanning"]).unwrap();
        assert_eq!(told[0].values, vec!["scanning".to_string()]);
    }

    #[test]
    fn get_state_returns_wire_strings() {
        let id = pid("p1");
        let mut api = api_with_prompt(&id);
        let fresh = api.get_state(USER, &id).unwrap();
        assert!(fresh.methods.is_empty());
        assert!(fresh.active.is_empty());
        assert_eq!(fresh.state, "idle");
        assert_eq!(fresh.result, None);
        assert_eq!((fresh.reason.as_str(), fresh.retry_after), ("", 0));

        api.report_state(USER, &id, "MethodsAvailable", &["face"])
            .unwrap();
        api.report_state(USER, &id, "ActiveMethods", &["face", "fingerprint"])
            .unwrap();
        api.report_state(USER, &id, "State", &["scanning"]).unwrap();
        api.report_state(USER, &id, "Result", &["failure"]).unwrap();
        let reply = api.get_state(USER, &id).unwrap();
        assert_eq!(reply.methods, vec!["face".to_string()]);
        assert_eq!(
            reply.active,
            vec!["face".to_string(), "fingerprint".to_string()]
        );
        assert_eq!(reply.state, "scanning".to_string());
        assert_eq!(reply.result, Some("failure".to_string()));
    }

    #[test]
    fn active_methods_is_a_list() {
        let id = pid("p1");
        let mut api = api_with_prompt(&id);
        for (values, expected) in [
            (vec![], vec![]),
            (vec!["face"], vec!["face"]),
            (vec!["face", "pin"], vec!["face", "pin"]),
        ] {
            api.report_state(USER, &id, "ActiveMethods", &values)
                .unwrap();
            let reply = api.get_state(USER, &id).unwrap();
            assert_eq!(reply.active, expected);
        }
    }

    #[test]
    fn a_locked_out_result_carries_the_seconds() {
        let id = pid("p1");
        let mut api = api_with_prompt(&id);
        api.subscribe(USER, ":1.1", &id).unwrap();

        let told = api
            .report_state(USER, &id, "Result", &["locked-out", "", "300"])
            .unwrap();
        assert_eq!(
            told[0].values,
            vec!["locked-out".to_string(), String::new(), "300".to_string()]
        );
        let reply = api.get_state(USER, &id).unwrap();
        assert_eq!(reply.result.as_deref(), Some("locked-out"));
        assert_eq!((reply.reason.as_str(), reply.retry_after), ("", 300));

        // A reason and no seconds, and a bare result, fill in what is left out.
        let told = api
            .report_state(USER, &id, "Result", &["failure", "too-dark"])
            .unwrap();
        assert_eq!(
            told[0].values,
            vec![
                "failure".to_string(),
                "too-dark".to_string(),
                "0".to_string()
            ]
        );
        let told = api.report_state(USER, &id, "Result", &["success"]).unwrap();
        assert_eq!(
            told[0].values,
            vec!["success".to_string(), String::new(), "0".to_string()]
        );
        let reply = api.get_state(USER, &id).unwrap();
        assert_eq!((reply.reason.as_str(), reply.retry_after), ("", 0));
    }

    #[test]
    fn store_refusals_pass_through_unchanged() {
        let id = pid("p1");
        let mut api = api_with_prompt(&id);
        let other = Caller {
            uid: Some(1001),
            peer: None,
        };
        assert_eq!(
            api.report_state(other, &id, "State", &["scanning"]),
            Err(ApiError::Denied)
        );

        let mut config = Config::new(vec![]);
        config.max_prompts_per_reporter = 1;
        let mut limited = Api::new(config);
        assert_eq!(limited.open_prompt(USER, &pid("p1"), Some(1000)), Ok(()));
        assert_eq!(
            limited.open_prompt(USER, &pid("p2"), Some(1000)),
            Err(ApiError::LimitReached)
        );
    }

    #[test]
    fn invalid_peer_names_are_refused() {
        let id = pid("p1");
        let mut api = api_with_prompt(&id);
        let too_long = format!(":{}", "a".repeat(255));
        for peer in ["", "no-colon", too_long.as_str()] {
            assert_eq!(
                api.subscribe(USER, peer, &id),
                Err(ApiError::InvalidArgument)
            );
        }
        assert_eq!(api.subscribe(USER, ":1.7", &id), Ok(()));
    }

    #[test]
    fn user_cannot_set_another_users_policy() {
        let tmp = crate::private_tempdir();
        let store = UserPolicyStore::new(tmp.path());
        let mut api = Api::new(Config::new(vec![990])).with_user_policy_store(Some(store));

        let tighter = "[methods]\nbiometrics_allowed = false\n";
        let valid = "[methods]\nface_requires_ir = true\n";

        let uid1000 = Caller {
            uid: Some(1000),
            peer: None,
        };
        let uid1001 = Caller {
            uid: Some(1001),
            peer: None,
        };

        api.set_user_policy(uid1000, tighter).unwrap();
        assert_eq!(api.get_user_policy(uid1001).unwrap(), "");

        api.set_user_policy(uid1001, valid).unwrap();
        assert_eq!(api.get_user_policy(uid1000).unwrap(), tighter);
        assert_eq!(api.get_user_policy(uid1001).unwrap(), valid);
    }

    #[test]
    fn unparseable_user_policy_is_refused_on_write() {
        let tmp = crate::private_tempdir();
        let store = UserPolicyStore::new(tmp.path());
        let mut api = Api::new(Config::new(vec![990])).with_user_policy_store(Some(store));

        let tighter = "[methods]\nbiometrics_allowed = false\n";
        let uid = Caller {
            uid: Some(1000),
            peer: None,
        };

        api.set_user_policy(uid, tighter).unwrap();
        assert!(matches!(
            api.set_user_policy(uid, "invalid = toml"),
            Err(ApiError::InvalidPolicy(_))
        ));
        assert_eq!(api.get_user_policy(uid).unwrap(), tighter);
    }

    #[test]
    fn oversized_user_policy_is_refused_on_write() {
        let tmp = crate::private_tempdir();
        let store = UserPolicyStore::new(tmp.path());
        let mut api = Api::new(Config::new(vec![990])).with_user_policy_store(Some(store));

        let uid = Caller {
            uid: Some(1000),
            peer: None,
        };
        let valid = "[methods]\nface_requires_ir = true\n";
        api.set_user_policy(uid, valid).unwrap();

        let oversized = "a".repeat(64 * 1024 + 1);
        assert_eq!(
            api.set_user_policy(uid, &oversized),
            Err(ApiError::InvalidArgument)
        );
        assert_eq!(api.get_user_policy(uid).unwrap(), valid);
    }

    #[test]
    fn user_policy_without_peer_credentials_is_refused() {
        let tmp = crate::private_tempdir();
        let mut api = Api::new(Config::new(vec![990]))
            .with_user_policy_store(Some(UserPolicyStore::new(tmp.path())));
        let tighter = "[methods]\nbiometrics_allowed = false\n";
        let no_uid = Caller {
            uid: None,
            peer: None,
        };

        assert_eq!(api.get_user_policy(no_uid), Err(ApiError::Denied));
        assert_eq!(api.set_user_policy(no_uid, tighter), Err(ApiError::Denied));
        // Nothing was stored for anyone, and a caller with a uid can still use the store.
        assert_eq!(api.get_user_policy(USER), Ok(String::new()));
        assert_eq!(api.set_user_policy(USER, tighter), Ok(()));
        assert_eq!(api.get_user_policy(no_uid), Err(ApiError::Denied));
    }

    #[test]
    fn user_policy_is_unavailable_without_a_store() {
        let mut api = Api::new(Config::new(vec![990]));

        assert_eq!(api.get_user_policy(USER), Err(ApiError::Unavailable));
        assert_eq!(api.set_user_policy(USER, ""), Err(ApiError::Unavailable));
    }

    /// A sink that keeps the events it is given.
    #[derive(Clone, Default)]
    struct Recorder(std::sync::Arc<std::sync::Mutex<Vec<Event>>>);

    impl crate::audit::AuditSink for Recorder {
        fn record(&self, event: &Event) {
            self.0.lock().unwrap().push(event.clone());
        }
    }

    impl Recorder {
        /// The events recorded so far.
        fn events(&self) -> Vec<Event> {
            self.0.lock().unwrap().clone()
        }
    }

    /// An `Api` that audits into a recorder.
    fn audited_api(config: Config) -> (Api, Recorder) {
        let recorder = Recorder::default();
        let api = Api::new(config).with_audit(Audit::new(Box::new(recorder.clone())));
        (api, recorder)
    }

    /// A store with an admin directory, in a temporary folder owned by the test's user.
    fn store_with_admin(tmp: &TempDir) -> (UserPolicyStore, std::path::PathBuf) {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let admin = tmp.path().join("policy.d");
        std::fs::create_dir(&admin).unwrap();
        std::fs::set_permissions(&admin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let owner = std::fs::metadata(&admin).unwrap().uid();
        let store = UserPolicyStore::new(tmp.path().join("users")).with_admin_layer(&admin, owner);
        (store, admin)
    }

    #[test]
    fn pin_only_fallback_is_audited_with_its_reason() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = crate::private_tempdir();
        let (store, admin) = store_with_admin(&tmp);
        let (api, recorder) = audited_api(Config::new(vec![]));
        let api = api.with_user_policy_store(Some(store));

        // A damaged admin file: PIN-only, blamed on the admin layer, one record.
        let file = admin.join("broken-secret-name.toml");
        std::fs::write(&file, "this is not a policy").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        let Ok(Policy::PinOnly(pin_only)) = api.policy_of(1000) else {
            panic!("a damaged admin file must give the PIN-only state");
        };
        assert_eq!(pin_only.fault, crate::policy::Fault::AdminLayer);
        assert_eq!(
            recorder.events(),
            vec![Event::policy_pin_only(
                1000,
                crate::policy::Fault::AdminLayer
            )]
        );
        // The record carries the uid and a fixed word, never the file name or the reason text.
        let fields = recorder.events()[0].fields();
        assert!(fields.contains(&("LH_UID", "1000".to_string())));
        assert!(fields.contains(&("LH_FAULT", "admin_layer".to_string())));
        assert!(fields
            .iter()
            .all(|(_, v)| !v.contains("broken-secret-name")));

        // A damaged user layer with sound admin layers: blamed on the user layer.
        std::fs::remove_file(&file).unwrap();
        let user_dir = tmp.path().join("users").join("1000");
        crate::private_dirs(&user_dir);
        std::fs::write(user_dir.join("policy.toml"), "also not a policy").unwrap();
        let Ok(Policy::PinOnly(pin_only)) = api.policy_of(1000) else {
            panic!("a damaged user layer must give the PIN-only state");
        };
        assert_eq!(pin_only.fault, crate::policy::Fault::UserLayer);
        assert_eq!(recorder.events().len(), 2);
        assert!(recorder.events()[1]
            .fields()
            .contains(&("LH_FAULT", "user_layer".to_string())));
    }

    /// ADR-0014 amendment, point 3: a caller reads what applies to them, and nothing else.
    #[test]
    fn a_user_reads_only_its_own_effective_policy() {
        let tmp = crate::private_tempdir();
        let (store, admin) = store_with_admin(&tmp);
        crate::write_admin_file(admin.join("zz-site-layer.toml"), "[pin]\nmin_length = 10\n")
            .unwrap();
        let mut api = Api::new(Config::new(vec![])).with_user_policy_store(Some(store));
        let user = |uid| Caller {
            uid: Some(uid),
            peer: None,
        };
        let layer = "[context.sudo]\nmethods = [\"pin\"]\nfactors = 1\nreverify_after = \"37m\"\n";
        assert_eq!(api.set_user_policy(user(1000), layer), Ok(()));

        let (own, managed) = api.get_effective_policy(user(1000)).unwrap();
        assert!(own.contains("\"37m\""), "{own}");
        assert!(own.contains("pin.min_length = 10"), "{own}");
        assert_eq!(managed, vec!["pin.min_length".to_string()]);

        let (other, managed) = api.get_effective_policy(user(1001)).unwrap();
        assert!(other.contains("pin.min_length = 10"), "{other}");
        assert_eq!(managed, vec!["pin.min_length".to_string()]);
        for hidden in ["37m", "1000", "zz-site-layer", "policy.d", "toml"] {
            assert!(
                !other.contains(hidden) && !managed.iter().any(|m| m.contains(hidden)),
                "user 1001 sees {hidden:?}: {other}"
            );
        }
    }

    #[test]
    fn the_pin_rules_name_the_required_and_disallowed_classes() {
        let tmp = crate::private_tempdir();
        let (store, admin) = store_with_admin(&tmp);
        crate::write_admin_file(
            admin.join("pin.toml"),
            "[pin]\nmin_length = 10\nmax_length = 40\ndigits = \"required\"\nspecial = \"disallowed\"\n",
        )
        .unwrap();
        let api = Api::new(Config::new(vec![])).with_user_policy_store(Some(store));
        let caller = Caller {
            uid: Some(1000),
            peer: None,
        };
        let rules = api.get_pin_rules(caller).unwrap();
        assert_eq!(rules.min_length, 10);
        assert_eq!(rules.max_length, 40);
        assert_eq!(rules.required, vec!["digits".to_string()]);
        assert_eq!(rules.disallowed, vec!["special".to_string()]);
    }

    #[test]
    fn the_policy_readers_refuse_a_caller_without_a_uid_and_need_a_store() {
        let tmp = crate::private_tempdir();
        let (store, _admin) = store_with_admin(&tmp);
        let anonymous = || Caller {
            uid: None,
            peer: None,
        };
        let known = Caller {
            uid: Some(1000),
            peer: None,
        };
        let api = Api::new(Config::new(vec![])).with_user_policy_store(Some(store));
        assert_eq!(api.get_effective_policy(anonymous()), Err(ApiError::Denied));
        assert_eq!(api.get_pin_rules(anonymous()), Err(ApiError::Denied));
        let bare = Api::new(Config::new(vec![]));
        assert_eq!(bare.get_effective_policy(known), Err(ApiError::Unavailable));
        assert_eq!(bare.get_pin_rules(known), Err(ApiError::Unavailable));
    }

    /// A caller of user `uid`, as the bus gives it.
    fn status_caller(uid: u32) -> Caller {
        Caller {
            uid: Some(uid),
            peer: None,
        }
    }

    /// An admin file that makes a context unsatisfiable: two factors, one method.
    const TOO_STRICT: &str = "[context.sudo]\nmethods = [\"pin\"]\nfactors = 2\n";

    /// The time of the status tests: seconds since the Unix epoch.
    fn at_1000() -> u64 {
        1_000
    }

    #[test]
    fn pin_first_is_not_said_for_a_locked_pin() {
        let item = |code: &str| StatusItem {
            code: code.to_string(),
            severity: linuxhello_dbus::status::Severity::Warning,
            sentence: String::new(),
            detail: None,
        };
        let probe = Probe {
            loads: Some(true),
            at: SET,
        };
        let (api, _tmp) = prompt_api("", probe);
        assert!(api.pin_first_helps(1000, "unlock", &[]));
        for code in [
            "pin-locked",
            "pin-lock-damaged",
            "tpm-cleared",
            "pin-paused: 5",
        ] {
            assert!(
                !api.pin_first_helps(1000, "unlock", &[item(code)]),
                "{code}"
            );
        }
        assert!(api.pin_first_helps(1000, "unlock", &[item("pin-expired")]));
    }

    #[test]
    fn status_tells_a_locked_user_the_minutes_left() {
        use crate::pinlock::service::{Limits, PinLockService};
        use crate::pinlock::store::PinLockFile;
        let tmp = crate::private_tempdir();
        let (store, _admin) = store_with_admin(&tmp);
        let uid = rustix::process::getuid().as_raw();
        // One wrong PIN starts a lockout of 7 minutes 10 seconds.
        let limits = Limits {
            max_attempts: 1,
            lockout_secs: 430,
            max_lockout_secs: 86_400,
        };
        let lock = PinLockService::start(
            PinLockFile::new(tmp.path().join("pinlock.toml"), uid),
            limits,
        );
        lock.record_failure(1000, 1_000).unwrap();
        let api = Api::new(Config::new(vec![]))
            .with_user_policy_store(Some(store))
            .with_pin_lock(Some(lock))
            .with_clock(at_1000);

        let locked = api.get_status(status_caller(1000)).unwrap();
        assert_eq!(
            locked,
            vec![(
                "pin-locked".to_string(),
                "warning".to_string(),
                "Your PIN is locked for 8 minutes.".to_string()
            )]
        );
        // The program that asks this user to sign in learns it before it asks for a PIN (#805).
        let id = prompt("p1");
        let mut api = api;
        api.open_prompt_from(on_peer(0, ":1.1"), ":1.1", &id, Some(1000))
            .unwrap();
        assert_eq!(
            prompt_codes(&api, on_peer(0, ":1.1"), &id, "unlock"),
            vec!["pin-locked"]
        );
        // Another user sees nothing of it, and no number of seconds or user appears.
        assert_eq!(api.get_status(status_caller(1001)).unwrap(), vec![]);
        let all = format!("{locked:?}");
        for hidden in ["430", "1000"] {
            assert!(!all.contains(hidden), "the status shows {hidden}: {all}");
        }
    }

    #[test]
    fn status_reports_a_damaged_lock_file_to_everyone() {
        use crate::pinlock::service::{Limits, PinLockService};
        use crate::pinlock::store::PinLockFile;
        use std::os::unix::fs::PermissionsExt;
        let tmp = crate::private_tempdir();
        let (store, _admin) = store_with_admin(&tmp);
        let uid = rustix::process::getuid().as_raw();
        let file = tmp.path().join("pinlock.toml");
        std::fs::write(&file, "broken").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        let limits = Limits {
            max_attempts: 5,
            lockout_secs: 900,
            max_lockout_secs: 86_400,
        };
        let lock = PinLockService::start(PinLockFile::new(&file, uid), limits);
        let api = Api::new(Config::new(vec![]))
            .with_user_policy_store(Some(store))
            .with_pin_lock(Some(lock))
            .with_clock(at_1000);
        for user in [1000, 1001] {
            let status = api.get_status(status_caller(user)).unwrap();
            assert_eq!(status.len(), 1, "{status:?}");
            assert_eq!(status[0].0, "pin-lock-damaged");
            assert_eq!(status[0].1, "severe");
            assert!(!format!("{status:?}").contains("pinlock"), "no file name");
        }
    }

    /// A probe whose answer is fixed.
    struct Fixed(Option<bool>);

    impl crate::methods::pin::KeyProbe for Fixed {
        fn key_loads(&self, _uid: u32) -> Option<bool> {
            self.0
        }
    }

    #[test]
    fn status_says_when_the_tpm_no_longer_holds_the_pin_key() {
        // Only a key that is known not to load is a condition; "yes" and "cannot tell" are not.
        for (answer, expected) in [(Some(false), 1), (Some(true), 0), (None, 0)] {
            let tmp = crate::private_tempdir();
            let (store, _admin) = store_with_admin(&tmp);
            let api = Api::new(Config::new(vec![]))
                .with_user_policy_store(Some(store))
                .with_key_probe(Some(std::sync::Arc::new(Fixed(answer))));
            let status = api.get_status(status_caller(1000)).unwrap();
            assert_eq!(status.len(), expected, "{answer:?}: {status:?}");
            if expected == 1 {
                assert_eq!(status[0].0, "tpm-cleared");
                assert_eq!(status[0].1, "severe");
            }
        }
    }

    /// A software TPM, with a PIN for user 1000 and none for 1001.
    struct SoftwareTpm(Option<bool>);

    impl KeyProbe for SoftwareTpm {
        fn key_loads(&self, _uid: u32) -> Option<bool> {
            None
        }
        fn pin_changed_at(&self, uid: u32) -> Option<u64> {
            (uid == 1000).then_some(0)
        }
        fn software_tpm(&self) -> Option<bool> {
            self.0
        }
    }

    /// The conditions of `uid` with that TPM, under the administrator's file `text` if there is one.
    fn status_on(tpm: Option<bool>, text: Option<&str>, uid: u32) -> Vec<(String, String, String)> {
        use std::os::unix::fs::PermissionsExt;
        let tmp = crate::private_tempdir();
        let (store, admin) = store_with_admin(&tmp);
        if let Some(text) = text {
            let file = admin.join("50-tpm.toml");
            std::fs::write(&file, text).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        Api::new(Config::new(vec![]))
            .with_user_policy_store(Some(store))
            .with_key_probe(Some(Arc::new(SoftwareTpm(tpm))))
            .get_status(status_caller(uid))
            .unwrap()
    }

    #[test]
    fn status_says_why_a_software_tpm_gets_no_pin() {
        let status = status_on(Some(true), None, 1001);
        assert_eq!(status.len(), 1, "{status:?}");
        assert_eq!((&*status[0].0, &*status[0].1), ("software-tpm", "warning"));
        assert!(status[0].2.starts_with("No PIN can be set"));
        // A chip, a TPM that cannot be asked, and an administrator who allows it: nothing to say.
        assert!(status_on(Some(false), None, 1001).is_empty());
        assert!(status_on(None, None, 1001).is_empty());
        let allowed = "[methods]\nrequire_hardware_tpm = false\n";
        assert!(status_on(Some(true), Some(allowed), 1001).is_empty());
    }

    #[test]
    fn status_warns_of_a_software_tpm_where_a_pin_is_set() {
        let status = status_on(Some(true), None, 1000);
        assert_eq!(status.len(), 1, "{status:?}");
        assert_eq!((&*status[0].0, &*status[0].1), ("software-tpm", "warning"));
        assert!(status[0].2.ends_with("Your PIN keeps working."));
    }

    /// R-20, #362: an answer got from the probe before, outside the state lock, is the one the
    /// status uses; the probe is not asked again.
    #[test]
    fn a_known_key_answer_is_used_and_the_probe_not_asked() {
        for (known, expected) in [(Some(false), 1), (Some(true), 0), (None, 0)] {
            let tmp = crate::private_tempdir();
            let (store, _admin) = store_with_admin(&tmp);
            // The probe would say the key is gone; the known answer wins.
            let api = Api::new(Config::new(vec![]))
                .with_user_policy_store(Some(store))
                .with_key_probe(Some(std::sync::Arc::new(Fixed(Some(false)))));
            let status = api
                .get_status_with(
                    status_caller(1000),
                    KeyAnswer::Known {
                        loads: known,
                        limits: None,
                        software: None,
                    },
                )
                .unwrap();
            assert_eq!(status.len(), expected, "{known:?}: {status:?}");
            let details = api
                .get_status_details_with(
                    status_caller(0),
                    KeyAnswer::Known {
                        loads: known,
                        limits: None,
                        software: None,
                    },
                )
                .unwrap();
            assert_eq!(details.len(), expected, "{known:?}: {details:?}");
        }
    }

    /// A probe that knows when the PIN was set, and says the key loads.
    struct SetAt(Option<u64>);

    impl crate::methods::pin::KeyProbe for SetAt {
        fn key_loads(&self, _uid: u32) -> Option<bool> {
            Some(true)
        }
        fn pin_changed_at(&self, _uid: u32) -> Option<u64> {
            self.0
        }
    }

    /// The time of the expiry tests: day 100 since the Unix epoch.
    fn at_day_100() -> u64 {
        100 * 86_400
    }

    /// The status of user 1000 with `admin` as the admin policy and a PIN set at `changed_at`.
    fn expiry_status(
        admin_text: Option<&str>,
        changed_at: Option<u64>,
    ) -> Vec<(String, String, String)> {
        let tmp = crate::private_tempdir();
        let (store, admin) = store_with_admin(&tmp);
        if let Some(text) = admin_text {
            crate::write_admin_file(admin.join("expiry.toml"), text).unwrap();
        }
        let api = Api::new(Config::new(vec![]))
            .with_user_policy_store(Some(store))
            .with_key_probe(Some(std::sync::Arc::new(SetAt(changed_at))))
            .with_clock(at_day_100);
        api.get_status(status_caller(1000)).unwrap()
    }

    #[test]
    fn status_says_a_pin_expires_soon_from_fourteen_days_before() {
        let thirty = Some("[pin]\nexpiry_days = 30\n");
        // Set on day 70: expires on day 100, now. Set on day 84: 14 days left. Day 85: 15 left.
        let soon = expiry_status(thirty, Some(84 * 86_400));
        assert_eq!(soon.len(), 1, "{soon:?}");
        assert_eq!(
            (soon[0].0.as_str(), soon[0].1.as_str()),
            ("pin-expires-soon: 14", "warning")
        );
        assert!(soon[0].2.contains("14 days"), "{soon:?}");
        assert!(expiry_status(thirty, Some(85 * 86_400)).is_empty());
        // Part of a day left counts as a whole day.
        let part = expiry_status(thirty, Some(70 * 86_400 + 1));
        assert!(part[0].2.contains("in 1 day."), "{part:?}");
    }

    #[test]
    fn pin_expires_soon_carries_the_days_as_its_parameter() {
        use linuxhello_dbus::status::days_of_pin_expires_soon;
        let thirty = Some("[pin]\nexpiry_days = 30\n");
        for (set_on_day, days) in [(84, 14), (80, 10), (71, 1)] {
            let soon = expiry_status(thirty, Some(set_on_day * 86_400));
            assert_eq!(days_of_pin_expires_soon(&soon[0].0), Some(days), "{soon:?}");
            assert!(soon[0].2.contains(&format!("in {days} day")), "{soon:?}");
        }
    }

    #[test]
    fn status_says_an_expired_pin_has_expired_and_still_works() {
        let expired = expiry_status(Some("[pin]\nexpiry_days = 30\n"), Some(70 * 86_400));
        assert_eq!(expired.len(), 1, "{expired:?}");
        assert_eq!(
            (expired[0].0.as_str(), expired[0].1.as_str()),
            ("pin-expired", "warning")
        );
        assert!(expired[0].2.contains("still works"));
    }

    #[test]
    fn no_expiry_is_reported_without_the_policy_key_or_without_a_pin() {
        // A PIN set on day 0 would have expired long ago under a 30-day policy.
        assert!(expiry_status(None, Some(0)).is_empty());
        assert!(expiry_status(Some("[pin]\nexpiry_days = 30\n"), None).is_empty());
    }

    /// A probe with a fixed answer for the key and for the time the PIN was set.
    struct Probe {
        loads: Option<bool>,
        at: Option<u64>,
    }

    impl crate::methods::pin::KeyProbe for Probe {
        fn key_loads(&self, _uid: u32) -> Option<bool> {
            self.loads
        }
        fn pin_changed_at(&self, _uid: u32) -> Option<u64> {
            self.at
        }
    }

    /// An API whose admin policy is `admin_text`, with `probe`, at day 100; and its directory.
    fn prompt_api(admin_text: &str, probe: Probe) -> (Api, TempDir) {
        let tmp = crate::private_tempdir();
        let (store, admin) = store_with_admin(&tmp);
        crate::write_admin_file(admin.join("prompt.toml"), admin_text).unwrap();
        let api = Api::new(Config::new(vec![]))
            .with_user_policy_store(Some(store))
            .with_key_probe(Some(std::sync::Arc::new(probe)))
            .with_clock(at_day_100);
        (api, tmp)
    }

    /// The codes of `GetPromptStatus` for `caller`.
    fn prompt_codes(api: &Api, caller: Caller, id: &str, context: &str) -> Vec<String> {
        api.get_prompt_status(caller, id, context)
            .unwrap()
            .into_iter()
            .map(|(code, _, _)| code)
            .collect()
    }

    /// Strict for sudo, PINs expire after 30 days.
    const STRICT_AND_EXPIRING: &str =
        "[context.sudo]\nmethods = [\"pin\"]\nfactors = 2\n[pin]\nexpiry_days = 30\n";

    #[test]
    fn prompt_status_answers_for_the_prompts_user() {
        let tmp = crate::private_tempdir();
        let (store, _admin) = store_with_admin(&tmp);
        // User 1001's own layer is damaged, so 1001 is PIN-only; user 1000's is fine.
        let damaged = store.path(1001);
        crate::private_dirs(damaged.parent().unwrap());
        std::fs::write(&damaged, "not a policy").unwrap();
        let mut api = Api::new(Config::new(vec![])).with_user_policy_store(Some(store));
        let (for_1001, for_1000) = (prompt("p1"), prompt("p2"));
        api.open_prompt_from(on_peer(0, ":1.1"), ":1.1", &for_1001, Some(1001))
            .unwrap();
        api.open_prompt_from(on_peer(0, ":1.1"), ":1.1", &for_1000, Some(1000))
            .unwrap();
        let root = || on_peer(0, ":1.1");
        assert_eq!(
            prompt_codes(&api, root(), &for_1001, "login"),
            vec!["policy-pin-only"]
        );
        assert!(prompt_codes(&api, root(), &for_1000, "login").is_empty());
        // The caller is root, whose own status is not what the prompt shows.
        assert!(api.get_status(status_caller(0)).unwrap().is_empty());
    }

    #[test]
    fn prompt_status_is_only_for_the_prompts_opener() {
        let (mut api, _tmp) = prompt_api(
            STRICT_AND_EXPIRING,
            Probe {
                loads: Some(false),
                at: None,
            },
        );
        let id = prompt("p1");
        api.open_prompt_from(on_peer(0, ":1.1"), ":1.1", &id, Some(1000))
            .unwrap();
        assert!(!prompt_codes(&api, on_peer(0, ":1.1"), &id, "login").is_empty());
        for stranger in [
            on_peer(0, ":1.2"),
            on_peer(1000, ":1.1"),
            on_peer(1001, ":1.3"),
        ] {
            assert_eq!(
                api.get_prompt_status(stranger, &id, "login"),
                Err(ApiError::Denied)
            );
        }
        let anonymous = Caller {
            uid: Some(0),
            peer: None,
        };
        assert_eq!(
            api.get_prompt_status(anonymous, &id, "login"),
            Err(ApiError::Denied)
        );
        let nobody = prompt("p2");
        api.open_prompt_from(on_peer(0, ":1.1"), ":1.1", &nobody, None)
            .unwrap();
        assert_eq!(
            api.get_prompt_status(on_peer(0, ":1.1"), &nobody, "login"),
            Err(ApiError::Denied)
        );
        assert_eq!(
            api.get_prompt_status(on_peer(0, ":1.1"), &prompt("p3"), "login"),
            Err(ApiError::Denied),
            "a prompt that does not exist"
        );
        assert_eq!(
            api.get_prompt_status(on_peer(0, ":1.1"), &id, "desktop"),
            Err(ApiError::InvalidArgument)
        );
        assert_eq!(
            api.get_prompt_status(on_peer(0, ":1.1"), "not an id", "login"),
            Err(ApiError::InvalidArgument)
        );
    }

    #[test]
    fn prompt_status_before_sign_in_says_only_why_it_may_fail() {
        // The PIN expired on day 100 and the TPM lost the key; a lowered TPM limit would be
        // shown to every user by GetStatus.
        let (mut api, _tmp) = prompt_api(
            STRICT_AND_EXPIRING,
            Probe {
                loads: Some(false),
                at: Some(70 * 86_400),
            },
        );
        let id = prompt("p1");
        api.open_prompt_from(on_peer(0, ":1.1"), ":1.1", &id, Some(1000))
            .unwrap();
        let all: Vec<String> = api
            .get_status(status_caller(1000))
            .unwrap()
            .into_iter()
            .map(|(c, _, _)| c)
            .collect();
        assert!(all.contains(&"pin-expired".to_string()), "{all:?}");
        assert_eq!(
            prompt_codes(&api, on_peer(0, ":1.1"), &id, "login"),
            vec!["tpm-cleared"]
        );
    }

    /// The codes that user 1000 is told in `context` when the TPM says `typed` to whether the PIN was
    /// typed since the start, with the policy `admin` and a PIN set at `at`.
    fn codes_after_start(
        admin: &str,
        context: &str,
        typed: Option<bool>,
        at: Option<u64>,
        loads: bool,
    ) -> Vec<String> {
        let loads = Some(loads);
        let (mut api, _tmp) = prompt_api(admin, Probe { loads, at });
        let (id, caller) = (prompt("p1"), on_peer(0, ":1.1"));
        api.open_prompt_from(caller, ":1.1", &id, Some(1000))
            .unwrap();
        api.get_prompt_status_after_start(on_peer(0, ":1.1"), &id, context, KeyAnswer::Ask, typed)
            .unwrap()
            .into_iter()
            .map(|(code, _, _)| code)
            .collect()
    }

    /// A moment at which the PIN of the tests was set, so that it has not expired.
    const SET: Option<u64> = Some(100 * 86_400);

    #[test]
    fn after_a_start_the_prompt_says_that_the_pin_comes_first() {
        for context in ["login", "unlock", "sudo"] {
            let codes = |typed| codes_after_start("", context, typed, SET, true);
            assert_eq!(codes(Some(false)), ["pin-first"], "{context}");
            assert!(codes(Some(true)).is_empty(), "the PIN was typed");
            assert!(codes(None).is_empty(), "the TPM did not say");
        }
    }

    #[test]
    fn pin_first_is_said_only_where_a_finger_or_a_face_would_count() {
        let pin_only = "[context.sudo]\nmethods = [\"pin\"]\n";
        let codes = |context| codes_after_start(pin_only, context, Some(false), SET, true);
        assert!(codes("sudo").is_empty());
        assert_eq!(codes("unlock"), ["pin-first"]);
        // A person without a PIN has none to type.
        assert!(codes_after_start("", "unlock", Some(false), None, true).is_empty());
    }

    #[test]
    fn pin_first_is_not_said_for_a_pin_that_the_tpm_lost() {
        let codes = codes_after_start("", "unlock", Some(false), SET, false);
        assert_eq!(codes, ["tpm-cleared"]);
    }

    #[test]
    fn prompt_status_names_only_this_context() {
        let (mut api, _tmp) = prompt_api(
            STRICT_AND_EXPIRING,
            Probe {
                loads: None,
                at: None,
            },
        );
        let id = prompt("p1");
        api.open_prompt_from(on_peer(0, ":1.1"), ":1.1", &id, Some(1000))
            .unwrap();
        assert_eq!(
            prompt_codes(&api, on_peer(0, ":1.1"), &id, "sudo"),
            vec!["context-unsatisfiable: sudo"]
        );
        assert!(prompt_codes(&api, on_peer(0, ":1.1"), &id, "unlock").is_empty());
    }

    #[test]
    fn prompt_status_tells_the_expiry_only_after_success() {
        let (mut api, _tmp) = prompt_api(
            STRICT_AND_EXPIRING,
            Probe {
                loads: Some(true),
                at: Some(70 * 86_400),
            },
        );
        let (ok, failed) = (prompt("p1"), prompt("p2"));
        for id in [&ok, &failed] {
            api.open_prompt_from(on_peer(0, ":1.1"), ":1.1", id, Some(1000))
                .unwrap();
            assert!(prompt_codes(&api, on_peer(0, ":1.1"), id, "login").is_empty());
        }
        let key = |id: &str| PromptId::parse(id).unwrap();
        api.agent_report(
            0,
            &key(&ok),
            Update::Result(Outcome::new(PromptResult::Success)),
        );
        api.agent_report(
            0,
            &key(&failed),
            Update::Result(Outcome::new(PromptResult::Failure)),
        );
        let after = api
            .get_prompt_status(on_peer(0, ":1.1"), &ok, "login")
            .unwrap();
        assert_eq!(after.len(), 1, "{after:?}");
        assert_eq!(
            (after[0].0.as_str(), after[0].1.as_str()),
            ("pin-expired", "warning")
        );
        assert!(prompt_codes(&api, on_peer(0, ":1.1"), &failed, "login").is_empty());
    }

    #[test]
    fn status_says_when_the_tpm_lowered_the_pin_limit() {
        use crate::pinlock::service::{Limits, PinLockService};
        use crate::pinlock::store::PinLockFile;
        let tmp = crate::private_tempdir();
        let (store, _admin) = store_with_admin(&tmp);
        let uid = rustix::process::getuid().as_raw();
        let limits = Limits {
            max_attempts: 5,
            lockout_secs: 900,
            max_lockout_secs: 86_400,
        };
        let lock = PinLockService::start_capped(
            PinLockFile::new(tmp.path().join("pinlock.toml"), uid),
            limits,
            Some(3),
        );
        let api = Api::new(Config::new(vec![]))
            .with_user_policy_store(Some(store))
            .with_pin_lock(Some(lock))
            .with_clock(at_1000);
        let status = api.get_status(status_caller(1000)).unwrap();
        assert_eq!(status.len(), 1, "{status:?}");
        assert_eq!(status[0].0, "tpm-dictionary-limit-low");
        assert_eq!(status[0].1, "warning");
        assert!(
            status[0].2.contains('3') && status[0].2.contains('1'),
            "{status:?}"
        );
    }

    #[test]
    fn status_is_scoped_to_the_caller() {
        let tmp = crate::private_tempdir();
        let (store, admin) = store_with_admin(&tmp);
        crate::write_admin_file(admin.join("strict.toml"), TOO_STRICT).unwrap();
        // User 1001's own layer is damaged; user 1000's is fine.
        let damaged = store.path(1001);
        crate::private_dirs(damaged.parent().unwrap());
        std::fs::write(&damaged, "not a policy").unwrap();
        let api = Api::new(Config::new(vec![])).with_user_policy_store(Some(store));

        let codes = |uid| -> Vec<String> {
            api.get_status(status_caller(uid))
                .unwrap()
                .into_iter()
                .map(|(code, _, _)| code)
                .collect()
        };
        assert_eq!(codes(1000), ["context-unsatisfiable: sudo"]);
        let theirs = codes(1001);
        assert!(
            theirs.contains(&"policy-pin-only".to_string()),
            "{theirs:?}"
        );
        assert!(!codes(1000).contains(&"policy-pin-only".to_string()));
        assert!(codes(1002).iter().all(|c| c != "policy-pin-only"));
    }

    #[test]
    fn status_never_carries_a_file_name() {
        let tmp = crate::private_tempdir();
        let (store, admin) = store_with_admin(&tmp);
        crate::write_admin_file(admin.join("broken-file.toml"), "this is not a policy").unwrap();
        let api = Api::new(Config::new(vec![])).with_user_policy_store(Some(store));
        let status = api.get_status(status_caller(1000)).unwrap();
        assert!(status.iter().any(|(code, _, _)| code == "policy-pin-only"));
        let all = format!("{status:?}");
        for name in ["broken-file", "policy.d", ".toml", "/"] {
            assert!(!all.contains(name), "the status names {name:?}: {all}");
        }
    }

    #[test]
    fn status_details_are_for_root_only() {
        let tmp = crate::private_tempdir();
        let (store, admin) = store_with_admin(&tmp);
        crate::write_admin_file(admin.join("broken-file.toml"), "this is not a policy").unwrap();
        let api = Api::new(Config::new(vec![])).with_user_policy_store(Some(store));

        let details = api.get_status_details(status_caller(0)).unwrap();
        assert!(
            details
                .iter()
                .any(|(_, _, _, detail)| detail.contains("broken-file")),
            "{details:?}"
        );
        assert_eq!(
            api.get_status_details(status_caller(1000)),
            Err(ApiError::Denied)
        );
        let anonymous = Caller {
            uid: None,
            peer: None,
        };
        assert_eq!(api.get_status_details(anonymous), Err(ApiError::Denied));
    }

    /// An index in which user 1000 has two passkeys at one website and one at another, and user
    /// 1001 one at a third.
    fn passkey_index(tmp: &TempDir) -> CredentialIndex {
        use linuxhello_tpm_provider::wire::Blobs;
        let index = CredentialIndex::new(tmp.path(), rustix::process::getuid().as_raw());
        let blobs = Blobs {
            public: vec![1; 20],
            private: vec![2; 30],
        };
        for (uid, handle, rp) in [
            (1000, 1, "shop.example"),
            (1000, 2, "bank.example"),
            (1000, 3, "shop.example"),
            (1001, 4, "other.example"),
        ] {
            let record = crate::credindex::Record {
                handle: [handle; 16],
                rp_id: rp.into(),
                rp_id_hash: crate::webauthn::rp_id_hash(rp),
                user_id: vec![handle; 8],
                user_name: Some("anna@mail.example".into()),
                user_display_name: Some("Anna".into()),
                provider: "tpm".into(),
                created_at: 1,
                site_key: blobs.clone(),
                key: blobs.clone(),
            };
            index.put(uid, record).expect("stored");
        }
        index
    }

    #[test]
    fn each_passkey_website_is_named_once_without_the_account() {
        let tmp = TempDir::new().unwrap();
        let index = passkey_index(&tmp);
        let api = Api::new(Config::new(vec![]));
        assert_eq!(
            api.list_passkey_websites(status_caller(1000), Some(&index)),
            Ok(vec!["bank.example".to_string(), "shop.example".to_string()])
        );
    }

    #[test]
    fn the_passkey_websites_are_only_the_callers_own() {
        let tmp = TempDir::new().unwrap();
        let index = passkey_index(&tmp);
        let api = Api::new(Config::new(vec![]));
        let of = |caller| api.list_passkey_websites(caller, Some(&index));
        assert_eq!(
            of(status_caller(1001)),
            Ok(vec!["other.example".to_string()])
        );
        // Root and a user without passkeys get their own answer, which is empty.
        assert_eq!(of(status_caller(0)), Ok(vec![]));
        assert_eq!(of(status_caller(1002)), Ok(vec![]));
        let nobody = Caller {
            uid: None,
            ..status_caller(1000)
        };
        assert_eq!(of(nobody), Err(ApiError::Denied));
    }

    #[test]
    fn a_passkey_list_that_cannot_be_trusted_is_damaged_never_empty() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TempDir::new().unwrap();
        let index = passkey_index(&tmp);
        let api = Api::new(Config::new(vec![]));
        // One that others can write, and one that does not parse.
        std::fs::set_permissions(index.path(1000), std::fs::Permissions::from_mode(0o666)).unwrap();
        std::fs::write(index.path(1001), "not a list").unwrap();
        for uid in [1000, 1001] {
            assert_eq!(
                api.list_passkey_websites(status_caller(uid), Some(&index)),
                Err(ApiError::Damaged)
            );
        }
        assert_eq!(
            api.list_passkey_websites(status_caller(1000), None),
            Err(ApiError::Unavailable)
        );
    }

    /// A probe with a record for user 1000 set at day 3, none for 1001, a damaged one for 1002.
    struct Records;

    impl KeyProbe for Records {
        fn key_loads(&self, _uid: u32) -> Option<bool> {
            Some(true)
        }
        fn pin_record(&self, uid: u32) -> crate::methods::pin::PinRecordState {
            use crate::methods::pin::PinRecordState;
            match uid {
                1000 => PinRecordState::Set(3 * 86_400),
                1002 => PinRecordState::Damaged,
                _ => PinRecordState::Absent,
            }
        }
    }

    #[test]
    fn pin_state_says_whether_the_callers_pin_is_set() {
        let api = Api::new(Config::new(vec![])).with_key_probe(Some(Arc::new(Records)));
        assert_eq!(
            api.get_pin_state(status_caller(1000)),
            Ok((true, 3 * 86_400))
        );
        assert_eq!(api.get_pin_state(status_caller(1001)), Ok((false, 0)));
        assert_eq!(
            api.get_pin_state(status_caller(1002)),
            Err(ApiError::Damaged)
        );
        let none = Api::new(Config::new(vec![]));
        assert_eq!(
            none.get_pin_state(status_caller(1000)),
            Err(ApiError::Unavailable)
        );
    }

    #[test]
    fn pin_state_is_only_the_callers_own() {
        let api = Api::new(Config::new(vec![])).with_key_probe(Some(Arc::new(Records)));
        // Root and any other user get their own answer, never user 1000's.
        assert_eq!(api.get_pin_state(status_caller(0)), Ok((false, 0)));
        assert_eq!(api.get_pin_state(status_caller(1001)), Ok((false, 0)));
        let nobody = Caller {
            uid: None,
            ..status_caller(1000)
        };
        assert_eq!(api.get_pin_state(nobody), Err(ApiError::Denied));
    }

    /// User 1000 has a PIN and 1001 has none; the TPM says what is in the field.
    struct Counting(Option<TpmLimits>);

    impl crate::methods::pin::KeyProbe for Counting {
        fn key_loads(&self, _uid: u32) -> Option<bool> {
            Some(true)
        }
        fn pin_changed_at(&self, uid: u32) -> Option<u64> {
            (uid != 1001).then_some(1_000)
        }
        fn tpm_limits(&self) -> Option<TpmLimits> {
            self.0
        }
    }

    /// An API whose TPM has counted `counted` wrong tries of 32 and forgets one in two hours; every person
    /// may be wrong five times.
    fn counting_api(counted: Option<u32>) -> (Api, tempfile::TempDir) {
        use crate::pinlock::service::{Limits, PinLockService};
        use crate::pinlock::store::PinLockFile;
        let tmp = crate::private_tempdir();
        let (store, _admin) = store_with_admin(&tmp);
        let limits = Limits {
            max_attempts: 5,
            lockout_secs: 900,
            max_lockout_secs: 86_400,
        };
        let uid = rustix::process::getuid().as_raw();
        let lock =
            PinLockService::start(PinLockFile::new(tmp.path().join("lock.toml"), uid), limits);
        let probe = Counting(counted.map(|counted| TpmLimits {
            counted,
            max_tries: 32,
            interval_secs: 7200,
            recovery_secs: 86_400,
        }));
        let api = Api::new(Config::new(vec![]))
            .with_user_policy_store(Some(store))
            .with_pin_lock(Some(lock))
            .with_clock(at_1000)
            .with_key_probe(Some(Arc::new(probe)));
        (api, tmp)
    }

    #[test]
    fn nobody_else_learns_of_wrong_pins() {
        let (api, _tmp) = counting_api(Some(0));
        let lock = api.pin_lock.clone().unwrap();
        for _ in 0..4 {
            let _ = lock.record_failure(1000, 900);
        }
        lock.record_pin_success(1000).unwrap();
        let said = |uid| -> Vec<(String, String)> {
            let status = api.get_status(status_caller(uid)).unwrap();
            let codes = status
                .into_iter()
                .map(|(code, severity, _)| (code, severity));
            codes
                .filter(|(code, _)| code.starts_with("wrong-pins"))
                .collect()
        };
        let code = "wrong-pins: 4,900,900".to_string();
        assert_eq!(said(1000), [(code.clone(), "warning".to_string())]);
        assert!(said(1001).is_empty() && said(0).is_empty());
        // Nobody else can tell it or make it go away, root included: the calls name no person.
        for uid in [0, 1001] {
            api.wrong_pins_told(&status_caller(uid)).unwrap();
            api.wrong_pins_seen(&status_caller(uid)).unwrap();
        }
        assert_eq!(said(1000), [(code.clone(), "warning".to_string())]);
        api.wrong_pins_told(&status_caller(1000)).unwrap();
        assert_eq!(said(1000), [(code, "info".to_string())]);
        api.wrong_pins_seen(&status_caller(1000)).unwrap();
        assert!(said(1000).is_empty());
        let nobody = Caller {
            uid: None,
            ..status_caller(1000)
        };
        assert_eq!(api.wrong_pins_seen(&nobody), Err(ApiError::Denied));
    }

    #[test]
    fn the_sign_in_screens_say_nothing_of_wrong_pins() {
        let (mut api, _tmp) = counting_api(Some(0));
        let lock = api.pin_lock.clone().unwrap();
        for _ in 0..4 {
            let _ = lock.record_failure(1000, 900);
        }
        let id = prompt("p1");
        api.open_prompt_from(on_peer(0, ":1.1"), ":1.1", &id, Some(1000))
            .unwrap();
        for context in linuxhello_dbus::status::CONTEXTS {
            let said = api
                .get_prompt_status(on_peer(0, ":1.1"), id.as_str(), context)
                .unwrap();
            assert!(
                said.iter().all(|(code, _, _)| !code.contains("wrong")),
                "{said:?}"
            );
        }
        assert!(api
            .get_status(status_caller(1000))
            .unwrap()
            .iter()
            .any(|(code, _, _)| code.starts_with("wrong-pins")));
    }

    #[test]
    fn a_held_back_pin_is_said_before_the_sign_in() {
        for (counted, expected) in [
            (0, None),
            (11, None),
            (12, Some("pin-pause-near: 4")),
            (15, Some("pin-pause-near: 1")),
            (16, Some("pin-paused: 120")),
            (18, Some("pin-paused: 360")),
            (32, Some("pin-paused: 2040")),
        ] {
            let (mut api, _tmp) = counting_api(Some(counted));
            let expected: Vec<&str> = expected.into_iter().collect();
            let status = api.get_status(status_caller(1000)).unwrap();
            let codes: Vec<&str> = status.iter().map(|(code, _, _)| &**code).collect();
            assert_eq!(codes, expected, "{counted}");
            assert!(status.iter().all(|(_, severity, _)| severity == "warning"));
            let id = prompt("p1");
            api.open_prompt_from(on_peer(0, ":1.1"), ":1.1", &id, Some(1000))
                .unwrap();
            assert_eq!(
                prompt_codes(&api, on_peer(0, ":1.1"), &id, "unlock"),
                expected,
                "{counted}"
            );
        }
    }

    #[test]
    fn a_paused_pin_is_not_asked_for_first_after_a_start() {
        for (counted, expected) in [(16, vec!["pin-paused: 120"]), (0, vec!["pin-first"])] {
            let (mut api, _tmp) = counting_api(Some(counted));
            let id = prompt("p1");
            api.open_prompt_from(on_peer(0, ":1.1"), ":1.1", &id, Some(1000))
                .unwrap();
            let codes: Vec<String> = api
                .get_prompt_status_after_start(
                    on_peer(0, ":1.1"),
                    &id,
                    "unlock",
                    KeyAnswer::Ask,
                    Some(false),
                )
                .unwrap()
                .into_iter()
                .map(|(code, _, _)| code)
                .collect();
            assert_eq!(codes, expected);
        }
    }

    #[test]
    fn the_pause_names_no_user() {
        for counted in [12, 16] {
            let (api, _tmp) = counting_api(Some(counted));
            let one = api.get_status(status_caller(1000)).unwrap();
            assert_eq!(one.len(), 1);
            assert_eq!(one, api.get_status(status_caller(1002)).unwrap());
            assert!(!format!("{one:?}").contains("100"), "{one:?}");
            // Nobody without a PIN hears of it.
            assert_eq!(api.get_status(status_caller(1001)).unwrap(), vec![]);
        }
    }

    #[test]
    fn the_status_says_who_can_end_a_pause() {
        let way_out = "use your account password";
        let said = |api: &Api, uid| api.get_status(status_caller(uid)).unwrap();
        let (api, _tmp) = counting_api(Some(16));
        let lock = api.pin_lock.clone().unwrap();
        assert!(said(&api, 1000)[0].2.contains(way_out));
        lock.end_early(1000, 1_000, Pause::On, true).unwrap();
        assert_eq!(said(&api, 1000), vec![], "this PIN works again");
        assert!(
            said(&api, 1002)[0].2.contains(way_out),
            "another's does not"
        );
        for _ in 0..3 {
            lock.reserve_pause_try(1000).unwrap().failed();
        }
        let again = said(&api, 1000);
        assert_eq!(again[0].0, "pin-paused: 120");
        assert!(!again[0].2.contains(way_out), "{again:?}");
        // One try before the limit nobody's PIN is checked, and no password changes that.
        let (api, _tmp) = counting_api(Some(31));
        let lock = api.pin_lock.clone().unwrap();
        assert!(!said(&api, 1000)[0].2.contains(way_out));
        lock.end_early(1000, 1_000, Pause::On, true).unwrap();
        assert!(said(&api, 1000)[0].0.starts_with("pin-paused"));
    }

    #[test]
    fn an_unreadable_tpm_count_claims_no_pause() {
        let (api, _tmp) = counting_api(None);
        assert_eq!(api.get_status(status_caller(1000)).unwrap(), vec![]);
    }

    #[test]
    fn status_codes_are_a_closed_set() {
        use linuxhello_dbus::status::{Severity, CODES, CONTEXTS, OTHER_CONTEXT};
        let tmp = crate::private_tempdir();
        let (store, admin) = store_with_admin(&tmp);
        // The schema accepts only the four contexts of `CONTEXTS`, so a name from a file cannot
        // reach a client (`linuxhello_dbus::status` keeps `other` for one that ever could).
        crate::write_admin_file(admin.join("odd.toml"), TOO_STRICT).unwrap();
        let api = Api::new(Config::new(vec![])).with_user_policy_store(Some(store));
        let status = api.get_status(status_caller(1000)).unwrap();
        assert!(!status.is_empty(), "{status:?}");
        for (code, severity, _sentence) in &status {
            let (base, parameter) = code
                .split_once(": ")
                .map_or((code.as_str(), None), |(b, p)| (b, Some(p)));
            assert!(CODES.contains(&base), "unknown code {code}");
            if let Some(parameter) = parameter {
                assert!(
                    (base == "context-unsatisfiable"
                        && (CONTEXTS.contains(&parameter) || parameter == OTHER_CONTEXT))
                        || linuxhello_dbus::status::minutes_of_pin_paused(code).is_some()
                        || linuxhello_dbus::status::tries_of_pin_pause_near(code).is_some()
                        || (base == "pin-expires-soon"
                            && linuxhello_dbus::status::days_of_pin_expires_soon(code).is_some()),
                    "unknown parameter {code}"
                );
            }
            assert!(Severity::ALL.iter().any(|s| s.as_wire() == severity));
        }
        assert!(status
            .iter()
            .any(|(code, _, _)| code == "context-unsatisfiable: sudo"));
    }

    /// A caller of user `uid` on the bus connection `peer`.
    fn on_peer(uid: u32, peer: &str) -> Caller {
        Caller {
            uid: Some(uid),
            peer: PeerName::new(peer),
        }
    }

    /// An API with a recorder, and a PIN socket in a temporary directory.
    fn pin_setup() -> (Api, Recorder, PinSocket, std::path::PathBuf, TempDir) {
        let dir = crate::private_tempdir();
        let path = dir.path().join("pin.sock");
        let uid = rustix::process::getuid().as_raw();
        let socket = PinSocket::bind(&path, uid).unwrap();
        let (api, recorder) = audited_api(Config::new(vec![]));
        (api, recorder, socket, path, dir)
    }

    /// A valid prompt id.
    fn prompt(name: &str) -> String {
        PromptId::derive("test", name, "s1").as_str().to_string()
    }

    #[test]
    fn enrolment_progress_reaches_the_subscribers_and_ends_nothing() {
        let mut api = Api::new(Config::new(vec![]));
        let id = prompt("enrol");
        api.open_prompt_from(on_peer(1000, ":1.5"), ":1.5", &id, Some(1000))
            .unwrap();
        api.subscribe(on_peer(1000, ":1.5"), ":1.5", &id).unwrap();
        let key = PromptId::parse(&id).unwrap();
        let notes = api.agent_report(
            1000,
            &key,
            Update::Progress(linuxhello_dbus::EnrolStep::Passed, 3, 0),
        );
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].signal, "EnrolProgress");
        assert_eq!(notes[0].values, ["passed", "3", "0"]);
        // The prompt has no result: the enrolment goes on.
        assert_eq!(
            api.get_state(on_peer(1000, ":1.5"), &id).unwrap().result,
            None
        );
        // And a client cannot send the signal itself.
        assert_eq!(
            api.report_state(
                on_peer(1000, ":1.5"),
                &id,
                "EnrolProgress",
                &["passed", "1", "0"]
            )
            .err(),
            Some(ApiError::InvalidArgument)
        );
    }

    #[test]
    fn reset_is_for_the_callers_own_user_or_root() {
        let mut api = Api::new(Config::new(vec![]));
        let own = prompt("own");
        api.open_prompt_from(on_peer(1000, ":1.5"), ":1.5", &own, Some(1000))
            .unwrap();
        let start = api.begin_reset(on_peer(1000, ":1.5"), &own).unwrap();
        assert_eq!((start.subject, start.needs_polkit), (1000, true));
        // One reset at a time on a prompt.
        assert_eq!(
            api.begin_reset(on_peer(1000, ":1.5"), &own).err(),
            Some(ApiError::LimitReached)
        );
        // Another connection of the same user may not use the prompt.
        assert_eq!(
            api.begin_reset(on_peer(1000, ":1.6"), &own).err(),
            Some(ApiError::Denied)
        );
        // Root resets another user without polkit.
        let other = prompt("other");
        api.open_prompt_from(on_peer(0, ":1.7"), ":1.7", &other, Some(1001))
            .unwrap();
        let start = api.begin_reset(on_peer(0, ":1.7"), &other).unwrap();
        assert_eq!((start.subject, start.needs_polkit), (1001, false));
    }

    #[test]
    fn only_the_opener_may_report_or_close_a_prompt() {
        let mut api = Api::new(Config::new(vec![]));
        let id = prompt("mine");
        api.open_prompt_from(on_peer(1000, ":1.1"), ":1.1", &id, Some(1000))
            .unwrap();
        // Another connection of the same user is refused, as for a prompt that does not exist.
        let other = on_peer(1000, ":1.2");
        assert_eq!(
            api.report_state(other, &id, "State", &["scanning"]).err(),
            Some(ApiError::Denied)
        );
        assert_eq!(api.close_prompt(other, &id), Err(ApiError::Denied));
        assert_eq!(
            api.close_prompt(other, &prompt("nothing")),
            Err(ApiError::Denied)
        );
        // It may still read the prompt, and the opener may change it.
        assert!(api.get_state(other, &id).is_ok());
        assert!(api
            .report_state(on_peer(1000, ":1.1"), &id, "State", &["scanning"])
            .is_ok());
        assert_eq!(api.close_prompt(on_peer(1000, ":1.1"), &id), Ok(()));
    }

    #[test]
    fn a_watcher_is_told_when_its_own_prompt_starts() {
        let mut api = Api::new(Config::new(vec![]));
        api.watch_prompts(on_peer(1000, ":1.9"), ":1.9").unwrap();
        api.watch_prompts(on_peer(1001, ":1.8"), ":1.8").unwrap();
        let id = PromptId::parse(&prompt("lock")).unwrap();
        let notes = api.started_notes(1000, &id, "unlock");
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(notes[0].peer, Peer(":1.9".into()));
        assert_eq!(notes[0].signal, "PromptStarted");
        assert_eq!(notes[0].values, ["unlock"]);
        // A watcher that left is told nothing.
        api.peer_left(":1.9");
        assert!(api.started_notes(1000, &id, "unlock").is_empty());
    }

    #[test]
    fn a_prompt_host_is_told_only_about_root_logins() {
        let mut api = Api::new(Config::new(vec![990]));
        api.watch_prompts(on_peer(990, ":1.3"), ":1.3").unwrap();
        api.watch_prompts(on_peer(1000, ":1.4"), ":1.4").unwrap();
        let id = PromptId::parse(&prompt("greeter")).unwrap();
        let told = |api: &Api, opener, context| {
            api.started_notes(opener, &id, context)
                .into_iter()
                .map(|n| n.peer.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(told(&api, 0, "login"), [":1.3"]);
        for context in ["sudo", "unlock", "session"] {
            assert!(told(&api, 0, context).is_empty(), "{context}");
        }
        // A prompt a user opened is told to that user only, never to the host.
        assert_eq!(told(&api, 1000, "login"), [":1.4"]);
    }

    #[test]
    fn watchers_are_limited_per_user() {
        let mut api = Api::new(Config::new(vec![]));
        for n in 0..4 {
            let peer = format!(":1.{n}");
            api.watch_prompts(on_peer(1000, &peer), &peer).unwrap();
        }
        // The same connection again changes nothing; a fifth is refused.
        assert!(api.watch_prompts(on_peer(1000, ":1.0"), ":1.0").is_ok());
        assert_eq!(
            api.watch_prompts(on_peer(1000, ":1.4"), ":1.4"),
            Err(ApiError::LimitReached)
        );
        // Another user has its own four.
        assert!(api.watch_prompts(on_peer(1001, ":1.5"), ":1.5").is_ok());
    }

    #[test]
    fn a_client_cannot_report_method_ended() {
        let mut api = Api::new(Config::new(vec![]));
        let id = prompt("ended");
        api.open_prompt_from(on_peer(1000, ":1.5"), ":1.5", &id, Some(1000))
            .unwrap();
        api.subscribe(on_peer(1000, ":1.5"), ":1.5", &id).unwrap();
        assert_eq!(
            api.report_state(
                on_peer(1000, ":1.5"),
                &id,
                "MethodEnded",
                &["fingerprint", "matched", "", "0"]
            )
            .err(),
            Some(ApiError::InvalidArgument)
        );
        // The Agent's own report reaches the subscriber as wire words.
        let key = PromptId::parse(&id).unwrap();
        let notes = api.agent_report(
            1000,
            &key,
            Update::MethodEnded(
                AuthMethod::Pin,
                linuxhello_dbus::MethodOutcome::Failed,
                PromptReason::NotRecognised,
                0,
            ),
        );
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].signal, "MethodEnded");
        assert_eq!(notes[0].values, ["pin", "failed", "not-recognised", "0"]);
    }

    #[test]
    fn expect_pin_for_another_users_prompt_is_denied() {
        let (mut api, recorder, socket, _path, _dir) = pin_setup();
        let id = prompt("p1");
        api.open_prompt_from(on_peer(1000, ":1.1"), ":1.1", &id, Some(1000))
            .unwrap();
        // The opener may; another user, another connection of the opener's user and a prompt
        // that does not exist all get the same refusal.
        assert_eq!(
            api.expect_pin(on_peer(1000, ":1.1"), Some(10), &id, Some(&socket)),
            Ok(())
        );
        let stranger = on_peer(1001, ":1.2");
        let other_connection = on_peer(1000, ":1.3");
        let nothing = prompt("nothing");
        for (caller, what) in [
            (stranger, &id),
            (other_connection, &id),
            (on_peer(1000, ":1.1"), &nothing),
        ] {
            assert_eq!(
                api.expect_pin(caller, Some(11), what, Some(&socket)),
                Err(ApiError::Denied)
            );
        }
        assert_eq!(recorder.events().len(), 3, "each refusal is audited once");
    }

    #[test]
    fn a_caller_without_a_process_id_is_denied() {
        let (mut api, _recorder, socket, _path, _dir) = pin_setup();
        let id = prompt("p1");
        api.open_prompt_from(on_peer(1000, ":1.1"), ":1.1", &id, Some(1000))
            .unwrap();
        assert_eq!(
            api.expect_pin(on_peer(1000, ":1.1"), None, &id, Some(&socket)),
            Err(ApiError::Denied)
        );
    }

    #[test]
    fn a_prompt_without_a_subject_is_denied() {
        let (mut api, _recorder, socket, _path, _dir) = pin_setup();
        let id = prompt("p1");
        api.open_prompt_from(on_peer(0, ":1.1"), ":1.1", &id, None)
            .unwrap();
        assert_eq!(
            api.expect_pin(on_peer(0, ":1.1"), Some(10), &id, Some(&socket)),
            Err(ApiError::Denied)
        );
    }

    #[test]
    fn a_malformed_prompt_id_is_invalid_argument() {
        let (api, _recorder, socket, _path, _dir) = pin_setup();
        assert_eq!(
            api.expect_pin(on_peer(1000, ":1.1"), Some(10), "not an id", Some(&socket)),
            Err(ApiError::InvalidArgument)
        );
    }

    #[test]
    fn expect_pin_without_a_pin_socket_is_unavailable() {
        let (mut api, recorder, _socket, _path, _dir) = pin_setup();
        let id = prompt("p1");
        api.open_prompt_from(on_peer(1000, ":1.1"), ":1.1", &id, Some(1000))
            .unwrap();
        assert_eq!(
            api.expect_pin(on_peer(1000, ":1.1"), Some(10), &id, None),
            Err(ApiError::Unavailable)
        );
        assert!(
            recorder.events().is_empty(),
            "an unavailable service is not a refusal"
        );
    }

    #[test]
    fn a_user_with_eight_calls_waiting_is_limit_reached() {
        let (mut api, _recorder, socket, _path, _dir) = pin_setup();
        let id = prompt("p1");
        api.open_prompt_from(on_peer(1000, ":1.1"), ":1.1", &id, Some(1000))
            .unwrap();
        // Eight waiting control calls are a user's share of the table (R-15, #357).
        for pid in 0..8 {
            assert_eq!(
                api.expect_pin(on_peer(1000, ":1.1"), Some(1000 + pid), &id, Some(&socket)),
                Ok(())
            );
        }
        assert_eq!(
            api.expect_pin(on_peer(1000, ":1.1"), Some(5000), &id, Some(&socket)),
            Err(ApiError::LimitReached)
        );
    }

    #[test]
    fn an_expected_process_may_send_one_pin() {
        use std::io::{Read, Write};
        let (mut api, _recorder, socket, path, _dir) = pin_setup();
        let (uid, pid) = (rustix::process::getuid().as_raw(), std::process::id());
        let id = prompt("p1");
        api.open_prompt_from(on_peer(uid, ":1.1"), ":1.1", &id, Some(uid))
            .unwrap();
        let send = |pin: &[u8]| {
            let mut stream = std::os::unix::net::UnixStream::connect(&path).unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut bytes = u16::try_from(pin.len()).unwrap().to_be_bytes().to_vec();
            bytes.extend_from_slice(pin);
            drop(stream.write_all(&bytes));
            drop(stream.shutdown(std::net::Shutdown::Write));
            let mut reply = [9_u8; 1];
            stream.read_exact(&mut reply).unwrap();
            reply[0]
        };
        let mut got = Vec::new();
        std::thread::scope(|scope| {
            // Before the call: refused. After it: accepted, once.
            let refused = scope.spawn(|| send(b"1234"));
            socket
                .serve_one(&mut |s| got.push((s.subject, s.pin.to_vec())))
                .unwrap();
            assert_eq!(refused.join().unwrap(), crate::pinsocket::REPLY_REFUSED);
            api.expect_pin(on_peer(uid, ":1.1"), Some(pid), &id, Some(&socket))
                .unwrap();
            let accepted = scope.spawn(|| send(b"1234"));
            socket
                .serve_one(&mut |s| got.push((s.subject, s.pin.to_vec())))
                .unwrap();
            assert_eq!(accepted.join().unwrap(), crate::pinsocket::REPLY_ACCEPTED);
            let again = scope.spawn(|| send(b"1234"));
            socket
                .serve_one(&mut |s| got.push((s.subject, s.pin.to_vec())))
                .unwrap();
            assert_eq!(again.join().unwrap(), crate::pinsocket::REPLY_REFUSED);
        });
        assert_eq!(got, vec![(uid, b"1234".to_vec())]);
    }

    /// An API with a policy store, a recorder, and a prompt of user 1000 on `:1.1` for 1000.
    fn authentication_setup() -> (Api, Recorder, TempDir, String) {
        let tmp = crate::private_tempdir();
        let (store, _admin) = store_with_admin(&tmp);
        let (api, recorder) = audited_api(Config::new(vec![]));
        let mut api = api.with_user_policy_store(Some(store));
        let id = prompt("p1");
        api.open_prompt_from(on_peer(1000, ":1.1"), ":1.1", &id, Some(1000))
            .unwrap();
        (api, recorder, tmp, id)
    }

    #[test]
    fn authenticate_for_another_users_prompt_is_denied() {
        let (mut api, recorder, _tmp, id) = authentication_setup();
        let other_user = on_peer(1001, ":1.2");
        let other_connection = on_peer(1000, ":1.3");
        let nothing = prompt("nothing");
        for (caller, what) in [
            (other_user, &id),
            (other_connection, &id),
            (on_peer(1000, ":1.1"), &nothing),
        ] {
            assert!(matches!(
                api.begin_authentication(caller, what, "login"),
                Err(ApiError::Denied)
            ));
        }
        assert_eq!(recorder.events().len(), 3, "each refusal is audited once");
        // A prompt opened for nobody in particular has no subject to authenticate.
        let none = prompt("none");
        api.open_prompt_from(on_peer(0, ":1.9"), ":1.9", &none, None)
            .unwrap();
        assert!(matches!(
            api.begin_authentication(on_peer(0, ":1.9"), &none, "login"),
            Err(ApiError::Denied)
        ));
    }

    #[test]
    fn authenticate_checks_its_arguments() {
        let (mut api, _recorder, _tmp, id) = authentication_setup();
        let opener = on_peer(1000, ":1.1");
        for context in ["", "Login", "root", "login ", "logins"] {
            assert!(matches!(
                api.begin_authentication(opener, &id, context),
                Err(ApiError::InvalidArgument)
            ));
        }
        assert!(matches!(
            api.begin_authentication(opener, "not an id", "login"),
            Err(ApiError::InvalidArgument)
        ));
        for context in ["login", "unlock", "sudo", "session"] {
            let (mut api, _recorder, _tmp, id) = authentication_setup();
            let start = api.begin_authentication(opener, &id, context).unwrap();
            assert_eq!(start.subject, 1000);
        }
    }

    #[test]
    fn a_part_uses_the_policy_of_its_context() {
        let opener = on_peer(1000, ":1.1");
        let start = |argument| {
            let (mut api, _recorder, _tmp, id) = authentication_setup();
            api.begin_authentication(opener, &id, argument)
        };
        let whole = start("unlock").unwrap();
        for (argument, part) in [
            ("unlock:pin", SignInPart::Pin),
            ("unlock:sensors", SignInPart::Sensors),
        ] {
            let start = start(argument).unwrap();
            assert_eq!((start.context.as_str(), start.part), ("unlock", part));
            assert_eq!(start.rule, whole.rule);
        }
        for refused in ["sudo:pin", "login:sensors", "unlock:face", "unlock:"] {
            assert!(
                matches!(start(refused), Err(ApiError::InvalidArgument)),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_second_authenticate_is_refused_while_one_runs() {
        let (mut api, _recorder, _tmp, id) = authentication_setup();
        let opener = on_peer(1000, ":1.1");
        let first = api.begin_authentication(opener, &id, "login").unwrap();
        assert!(matches!(
            api.begin_authentication(opener, &id, "sudo"),
            Err(ApiError::LimitReached)
        ));
        // The end of the first frees the prompt.
        let ended = Update::Result(Outcome::new(PromptResult::Failure));
        api.agent_report(1000, &first.prompt, ended);
        assert!(api.begin_authentication(opener, &id, "sudo").is_ok());
    }

    /// The `LH_EVENT` and `LH_OUTCOME` words of each event in `events`.
    fn words(events: &[Event]) -> Vec<(String, String)> {
        events
            .iter()
            .map(|event| {
                let field = |name: &str| {
                    event
                        .fields()
                        .into_iter()
                        .find(|(key, _)| *key == name)
                        .map(|(_, value)| value)
                        .unwrap_or_default()
                };
                (field("LH_EVENT"), field("LH_OUTCOME"))
            })
            .collect()
    }

    #[test]
    fn a_finished_sign_in_is_audited_with_its_result_and_user() {
        // R-12, #354: sign-in outcomes left no record.
        let (mut api, recorder, _tmp, id) = authentication_setup();
        let opener = on_peer(1000, ":1.1");
        let start = api.begin_authentication(opener, &id, "login").unwrap();
        assert!(
            recorder.events().is_empty(),
            "nothing is recorded at the start"
        );
        let ended = Update::Result(Outcome::new(PromptResult::Success));
        api.agent_report(1000, &start.prompt, ended);
        let events = recorder.events();
        assert_eq!(
            words(&events),
            [("sign_in".to_string(), "success".to_string())]
        );
        assert!(events[0].fields().contains(&("LH_UID", "1000".to_string())));
    }

    #[test]
    fn a_pin_set_a_pin_change_a_reset_and_an_enrolment_are_audited() {
        // R-12, #354: none of them left a record.
        let (mut api, recorder, _tmp, id) = authentication_setup();
        let opener = on_peer(1000, ":1.1");
        let steps = [
            (Action::PinSet, PromptResult::Success, "pin_set", "success"),
            (
                Action::PinChange,
                PromptResult::Failure,
                "pin_change",
                "failure",
            ),
            (Action::Reset, PromptResult::Success, "reset", "success"),
            (
                Action::Enrolment,
                PromptResult::Cancelled,
                "enrolment",
                "cancelled",
            ),
        ];
        for (action, result, _, _) in steps {
            let start = match action {
                Action::PinSet => api.begin_pin_change(opener, &id, false, false).unwrap(),
                Action::PinChange | Action::Enrolment => {
                    api.begin_pin_change(opener, &id, true, true).unwrap()
                }
                _ => {
                    let reset = api.begin_reset(opener, &id).unwrap();
                    api.agent_report(1000, &reset.prompt, Update::Result(Outcome::new(result)));
                    continue;
                }
            };
            api.set_job_action(1000, &start.prompt, action);
            api.agent_report(1000, &start.prompt, Update::Result(Outcome::new(result)));
        }
        let expected: Vec<(String, String)> = steps
            .iter()
            .map(|(_, _, event, outcome)| ((*event).to_string(), (*outcome).to_string()))
            .collect();
        assert_eq!(words(&recorder.events()), expected);
    }

    #[test]
    fn the_passkey_list_closes_after_five_minutes_and_at_a_lock() {
        let (api, _recorder, _tmp, id) = authentication_setup();
        let locks = Arc::new(Locks::default());
        let mut api = api.with_locks(Arc::clone(&locks));
        let opener = on_peer(1000, ":1.1");
        let seconds = std::time::Duration::from_secs;
        let open_at = |api: &mut Api, now| {
            api.advance(seconds(now));
            let start = api.begin_pin_change(opener, &id, true, true).unwrap();
            let handles = vec![[7; 16], [8; 16]];
            assert!(api.open_passkey_list(1000, &start.prompt, start.generation, handles));
            let ok = Update::Result(Outcome::new(PromptResult::Success));
            api.agent_report(1000, &start.prompt, ok);
            start
        };
        let start = open_at(&mut api, 100);
        let numbered = vec![(1, [7; 16]), (2, [8; 16])];
        api.advance(seconds(399));
        assert_eq!(api.passkey_list(opener, &id), Ok((1000, numbered)));
        // The prompt is in use and stays; the list does not.
        let alive = Update::State(linuxhello_dbus::PromptState::Idle);
        api.agent_report(1000, &start.prompt, alive);
        api.advance(seconds(400));
        assert_eq!(api.prompt_subject(&opener, &id), Some(1000));
        assert_eq!(api.passkey_list(opener, &id), Err(ApiError::Denied));
        // A new PIN opens it again, and a lock closes it.
        open_at(&mut api, 401);
        assert!(api.passkey_list(opener, &id).is_ok());
        locks.note();
        assert_eq!(api.passkey_list(opener, &id), Err(ApiError::Denied));
    }

    #[test]
    fn a_pin_typed_at_a_prompt_that_was_opened_again_opens_no_passkey_list() {
        let (mut api, _recorder, _tmp, id) = authentication_setup();
        let opener = on_peer(1000, ":1.1");
        let old = api.begin_pin_change(opener, &id, true, true).unwrap();
        api.open_prompt_from(opener, ":1.1", &id, Some(1000))
            .unwrap();
        let handles = vec![[7; 16]];
        assert!(!api.open_passkey_list(1000, &old.prompt, old.generation, handles.clone()));
        let new = api.begin_pin_change(opener, &id, true, true).unwrap();
        assert!(!api.open_passkey_list(1000, &old.prompt, old.generation, handles));
        assert_ne!(old.generation, new.generation);
        assert_eq!(api.passkey_list(opener, &id), Err(ApiError::Denied));
    }

    /// `SetPin`, `ChangePin`, `SetPasskeyFile` and every other call that takes a person's PIN start
    /// here: a prompt that root opened for someone else is not enough (ADR-0021, amendments of
    /// 2026-11-20 and 2026-12-23, P-87).
    #[test]
    fn root_starts_no_pin_job_on_another_users_prompt() {
        let (mut api, _recorder, _tmp, _id) = authentication_setup();
        let root = || on_peer(0, ":1.9");
        let id = prompt("root-for-1000");
        api.open_prompt_from(root(), ":1.9", &id, Some(1000))
            .unwrap();
        for (change, has_pin) in [(false, false), (true, true)] {
            let started = api.begin_pin_change(root(), &id, change, has_pin);
            assert!(matches!(started, Err(ApiError::Denied)));
        }
    }

    #[test]
    fn the_admin_window_follows_the_rules_of_sudo() {
        let (mut api, _recorder, _tmp, id) = authentication_setup();
        let opener = on_peer(1000, ":1.1");
        let mut started = |context| {
            let start = api.begin_authentication(opener, &id, context).unwrap();
            let ended = Update::Result(Outcome::new(PromptResult::Failure));
            api.agent_report(1000, &start.prompt, ended);
            start
        };
        let (window, sudo) = (started(ADMIN_WINDOW), started("sudo"));
        assert_eq!((window.context, window.part), (sudo.context, sudo.part));
        assert_eq!(window.rule, sudo.rule);
        assert!(window.admin_window && !sudo.admin_window);
        for other in ["admin-window:pin", "Admin-window", "admin-window "] {
            let refused = api.begin_authentication(opener, &id, other);
            assert_eq!(refused.err(), Some(ApiError::InvalidArgument), "{other}");
        }
        let for_another = api.begin_authentication(opener, &id, "admin-window:7");
        assert_eq!(for_another.err(), Some(ApiError::Denied), "only root");
    }

    #[test]
    fn the_admin_window_names_who_shows_it_in_one_way() {
        assert_eq!(admin_window("admin-window"), Some(None));
        assert_eq!(admin_window("admin-window:4711"), Some(Some(4711)));
        for other in [
            "sudo",
            "admin-window:",
            "admin-window:0",
            "admin-window:07",
            "admin-window:+7",
            "admin-window:-7",
            "admin-window: 7",
            "admin-window:7:8",
            "admin-window:4294967296",
            "admin-windows",
        ] {
            assert_eq!(admin_window(other), None, "{other}");
        }
    }

    #[test]
    fn two_questions_for_the_password_are_one_wait_until_both_end() {
        let waits = PasswordWaits::default();
        let (first, second) = (waits.begin(1000), waits.begin(1000));
        assert!(waits.waits_for(1000) && !waits.waits_for(1001));
        drop(first);
        assert!(waits.waits_for(1000));
        // A job that panics ends its question too.
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _second = second;
            panic!("the job fails");
        }));
        assert!(panicked.is_err() && !waits.waits_for(1000));
    }

    #[test]
    fn the_wait_for_one_persons_password_refuses_only_that_persons_admin_window() {
        let (mut api, _recorder, _tmp, id) = authentication_setup();
        let opener = on_peer(1000, ":1.1");
        let other = api.password_waits.begin(1001);
        assert!(api.begin_authentication(opener, &id, ADMIN_WINDOW).is_ok());
        drop(other);
        let (mut api, _recorder, _tmp, id) = authentication_setup();
        let _own = api.password_waits.begin(1000);
        // Who may not use the prompt learns nothing about the wait.
        let stranger = api.begin_authentication(on_peer(1000, ":1.2"), &id, ADMIN_WINDOW);
        assert_eq!(stranger.err(), Some(ApiError::Denied));
        let refused = api.begin_authentication(opener, &id, ADMIN_WINDOW);
        assert_eq!(refused.err(), Some(ApiError::Unavailable));
        assert!(api.begin_authentication(opener, &id, "sudo").is_ok());
    }

    #[test]
    fn a_flood_of_failed_sign_ins_is_rate_limited_per_user() {
        // A user may repeat a failing sign-in as fast as it fails; the journal must not fill.
        let (mut api, recorder, _tmp, id) = authentication_setup();
        let opener = on_peer(1000, ":1.1");
        for _ in 0..50 {
            let start = api.begin_authentication(opener, &id, "login").unwrap();
            let failed = Update::Result(Outcome::new(PromptResult::Failure));
            api.agent_report(1000, &start.prompt, failed);
        }
        assert!(recorder.events().len() <= 6, "{}", recorder.events().len());
        // A success is always recorded.
        let start = api.begin_authentication(opener, &id, "login").unwrap();
        let ok = Update::Result(Outcome::new(PromptResult::Success));
        api.agent_report(1000, &start.prompt, ok);
        let last = words(&recorder.events()).pop().unwrap();
        assert_eq!(last, ("sign_in".to_string(), "success".to_string()));
    }

    #[test]
    fn a_result_of_a_replaced_prompts_job_does_not_land_on_the_new_prompt() {
        // R-21, #363: the same connection opens the prompt again while a job runs. The job is
        // stopped, and what it reports later belongs to the old prompt and is dropped, even a
        // `success`; the new prompt can start its own authentication at once.
        let (mut api, _recorder, _tmp, id) = authentication_setup();
        let opener = on_peer(1000, ":1.1");
        let old = api.begin_authentication(opener, &id, "login").unwrap();
        api.open_prompt_from(opener, ":1.1", &id, Some(1000))
            .unwrap();
        assert!(
            old.stop.is_cancelled(),
            "the replaced prompt's job is stopped"
        );
        let new = api.begin_authentication(opener, &id, "sudo").unwrap();
        assert_ne!(old.generation, new.generation);
        let late = Update::Result(Outcome::new(PromptResult::Success));
        api.job_report(1000, &parse_prompt(&id).unwrap(), old.generation, late);
        assert_eq!(
            api.get_state(opener, &id).unwrap().result,
            None,
            "a late result of the old job is not applied to the new prompt"
        );
        let own = Update::Result(Outcome::new(PromptResult::Failure));
        api.job_report(1000, &parse_prompt(&id).unwrap(), new.generation, own);
        assert_eq!(
            api.get_state(opener, &id).unwrap().result.as_deref(),
            Some("failure"),
            "the new job's own result is applied"
        );
    }

    #[test]
    fn a_result_of_a_closed_prompts_job_does_not_land_on_a_prompt_opened_later() {
        // R-21, #363: after a close the job's entry used to live until the thread reported, so a
        // prompt opened under the same id got `LimitReached` and then the old result.
        let (mut api, _recorder, _tmp, id) = authentication_setup();
        let opener = on_peer(1000, ":1.1");
        let old = api.begin_authentication(opener, &id, "login").unwrap();
        api.close_prompt(opener, &id).unwrap();
        assert!(old.stop.is_cancelled());
        api.open_prompt_from(opener, ":1.1", &id, Some(1000))
            .unwrap();
        let new = api.begin_authentication(opener, &id, "login").unwrap();
        let late = Update::Result(Outcome::new(PromptResult::Success));
        api.job_report(1000, &parse_prompt(&id).unwrap(), old.generation, late);
        assert_eq!(api.get_state(opener, &id).unwrap().result, None);
        assert_ne!(old.generation, new.generation);
    }

    #[test]
    fn a_stopped_job_still_counts_against_the_budget_until_it_ends() {
        // R-05 and R-21 together: stopping a job by replacing its prompt must not let a user start
        // an endless number of new ones while the old threads wind down.
        let (mut api, _recorder, _tmp, _id) = authentication_setup();
        let opener = on_peer(1000, ":1.1");
        let mut old = Vec::new();
        for n in 0..MAX_RUNNING_PER_USER {
            let id = prompt(&format!("retire{n}"));
            api.open_prompt_from(opener, ":1.1", &id, Some(1000))
                .unwrap();
            old.push((
                id.clone(),
                api.begin_authentication(opener, &id, "login").unwrap(),
            ));
        }
        for (id, _) in &old {
            api.open_prompt_from(opener, ":1.1", id, Some(1000))
                .unwrap();
        }
        assert!(matches!(
            api.begin_authentication(opener, &old[0].0, "login"),
            Err(ApiError::LimitReached)
        ));
        let ended = Update::Result(Outcome::new(PromptResult::Cancelled));
        api.job_report(
            1000,
            &parse_prompt(&old[0].0).unwrap(),
            old[0].1.generation,
            ended,
        );
        assert!(api.begin_authentication(opener, &old[0].0, "login").is_ok());
    }

    #[test]
    fn a_user_cannot_run_more_jobs_than_the_limit() {
        // R-05, #348: a user may open many prompts, but only MAX_RUNNING_PER_USER jobs run at once,
        // so one local user cannot use up the threads of the whole Agent. Another user is not held
        // back, and the end of a job makes room.
        let (mut api, _recorder, _tmp, _id) = authentication_setup();
        let opener = on_peer(1000, ":1.1");
        let mut started = Vec::new();
        for n in 0..MAX_RUNNING_PER_USER {
            let id = prompt(&format!("jobs{n}"));
            api.open_prompt_from(opener, ":1.1", &id, Some(1000))
                .unwrap();
            started.push(api.begin_authentication(opener, &id, "login").unwrap());
        }
        let one_more = prompt("one-more");
        api.open_prompt_from(opener, ":1.1", &one_more, Some(1000))
            .unwrap();
        assert!(matches!(
            api.begin_authentication(opener, &one_more, "login"),
            Err(ApiError::LimitReached)
        ));
        // Another user is not held back by it.
        let other = prompt("other-user");
        api.open_prompt_from(on_peer(1001, ":1.2"), ":1.2", &other, Some(1001))
            .unwrap();
        assert!(api
            .begin_authentication(on_peer(1001, ":1.2"), &other, "login")
            .is_ok());
        // A job that ends makes room.
        let ended = Update::Result(Outcome::new(PromptResult::Failure));
        api.agent_report(1000, &started[0].prompt, ended);
        assert!(api.begin_authentication(opener, &one_more, "login").is_ok());
    }

    #[test]
    fn root_has_a_budget_per_user_and_a_ceiling() {
        // The login screen opens prompts as root for many users: one user's prompts use up that
        // user's budget and nobody else's, and root's jobs together are bounded.
        let (mut api, _recorder, _tmp, _id) = authentication_setup();
        let root = on_peer(0, ":1.9");
        for n in 0..MAX_RUNNING_PER_USER {
            let id = prompt(&format!("root-job{n}"));
            api.open_prompt_from(root, ":1.9", &id, Some(1000)).unwrap();
            assert!(api.begin_authentication(root, &id, "login").is_ok());
        }
        let one_more = prompt("root-one-more");
        api.open_prompt_from(root, ":1.9", &one_more, Some(1000))
            .unwrap();
        assert!(matches!(
            api.begin_authentication(root, &one_more, "login"),
            Err(ApiError::LimitReached)
        ));
        // Another user's login is not held back by it.
        let other = prompt("root-other-user");
        api.open_prompt_from(root, ":1.9", &other, Some(1001))
            .unwrap();
        assert!(api.begin_authentication(root, &other, "login").is_ok());
    }

    #[test]
    fn root_jobs_together_stay_under_the_ceiling() {
        let (mut api, _recorder, _tmp, _id) = authentication_setup();
        let root = on_peer(0, ":1.9");
        for n in 0..MAX_RUNNING_FOR_ROOT {
            let uid = 2000 + u32::try_from(n).unwrap();
            let id = prompt(&format!("ceiling{n}"));
            api.open_prompt_from(root, ":1.9", &id, Some(uid)).unwrap();
            assert!(api.begin_authentication(root, &id, "login").is_ok());
        }
        let one_more = prompt("ceiling-one-more");
        api.open_prompt_from(root, ":1.9", &one_more, Some(5000))
            .unwrap();
        assert!(matches!(
            api.begin_authentication(root, &one_more, "login"),
            Err(ApiError::LimitReached)
        ));
    }

    #[test]
    fn closing_the_prompt_stops_its_authentication() {
        let (mut api, _recorder, _tmp, id) = authentication_setup();
        let opener = on_peer(1000, ":1.1");
        let start = api.begin_authentication(opener, &id, "login").unwrap();
        assert!(!start.stop.is_cancelled());
        api.close_prompt(opener, &id).unwrap();
        assert!(start.stop.is_cancelled());

        // The opener leaving the bus does the same.
        let id2 = prompt("p2");
        api.open_prompt_from(on_peer(1000, ":1.5"), ":1.5", &id2, Some(1000))
            .unwrap();
        let start = api
            .begin_authentication(on_peer(1000, ":1.5"), &id2, "login")
            .unwrap();
        api.peer_left(":1.5");
        assert!(start.stop.is_cancelled());
    }

    #[test]
    fn authenticate_without_a_policy_store_is_unavailable() {
        let (mut api, _recorder) = audited_api(Config::new(vec![]));
        let id = prompt("p1");
        api.open_prompt_from(on_peer(1000, ":1.1"), ":1.1", &id, Some(1000))
            .unwrap();
        assert!(matches!(
            api.begin_authentication(on_peer(1000, ":1.1"), &id, "login"),
            Err(ApiError::Unavailable)
        ));
    }

    #[test]
    fn the_orchestrators_reports_become_signals_for_the_subscribers() {
        let (mut api, _recorder, _tmp, id) = authentication_setup();
        let opener = on_peer(1000, ":1.1");
        api.subscribe(on_peer(1000, ":1.1"), ":1.7", &id).unwrap();
        let start = api.begin_authentication(opener, &id, "login").unwrap();
        let notes = api.agent_report(
            1000,
            &start.prompt,
            Update::Active(vec![AuthMethod::Fingerprint]),
        );
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].signal, "ActiveMethods");
        assert_eq!(notes[0].values, vec!["fingerprint".to_string()]);
        // A report for a prompt that is gone changes nothing and sends nothing.
        let gone = PromptId::parse(&prompt("gone")).unwrap();
        assert!(api
            .agent_report(1000, &gone, Update::State(PromptState::Idle))
            .is_empty());
    }

    #[test]
    fn a_sound_policy_is_not_audited() {
        let tmp = crate::private_tempdir();
        let (store, _admin) = store_with_admin(&tmp);
        let (api, recorder) = audited_api(Config::new(vec![]));
        let api = api.with_user_policy_store(Some(store));
        assert!(matches!(api.policy_of(1000), Ok(Policy::Effective(_))));
        assert!(recorder.events().is_empty());
    }

    #[test]
    fn the_policy_is_unavailable_without_a_store() {
        let (api, recorder) = audited_api(Config::new(vec![]));
        assert_eq!(api.policy_of(1000), Err(ApiError::Unavailable));
        assert!(recorder.events().is_empty());
    }

    #[test]
    fn a_layer_that_is_stored_but_not_synced_counts_as_stored() {
        let tmp = crate::private_tempdir();
        let store = UserPolicyStore::new(tmp.path()).with_dir_sync(std::sync::Arc::new(|_| {
            Err(std::io::Error::other("the disk is gone"))
        }));
        let (api, recorder) = audited_api(Config::new(vec![]));
        let mut api = api.with_user_policy_store(Some(store));
        let tighter = "[methods]\nbiometrics_allowed = false\n";
        assert_eq!(api.set_user_policy(USER, tighter), Ok(()));
        assert_eq!(api.get_user_policy(USER), Ok(tighter.to_string()));
        assert_eq!(recorder.events(), vec![Event::user_policy_set(1000)]);
    }

    #[test]
    fn a_damaged_layer_is_reported_as_damaged_and_can_be_replaced() {
        let tmp = crate::private_tempdir();
        let store = UserPolicyStore::new(tmp.path());
        crate::private_dirs(store.path(1000).parent().unwrap());
        std::fs::write(store.path(1000), [0xff, 0xfe]).unwrap();
        let (api, recorder) = audited_api(Config::new(vec![]));
        let mut api = api.with_user_policy_store(Some(store));
        assert_eq!(api.get_user_policy(USER), Err(ApiError::Damaged));
        // A damaged store is not a refusal of the caller: nothing is audited as one.
        assert!(recorder.events().is_empty());
        assert_eq!(
            api.set_user_policy(USER, "[methods]\nbiometrics_allowed = false\n"),
            Ok(())
        );
    }

    #[test]
    fn a_client_cannot_report_a_closed_signal() {
        let mut api = Api::new(Config::new(vec![]));
        api.open_prompt(USER, &pid("p1"), Some(1000)).unwrap();
        assert_eq!(
            api.report_state(USER, &pid("p1"), "Closed", &[]),
            Err(ApiError::InvalidArgument)
        );
    }

    #[test]
    fn closures_are_one_signal_per_subscriber_naming_only_the_prompt() {
        let mut api = Api::new(Config::new(vec![]));
        let id = pid("p1");
        api.open_prompt_from(USER, ":1.1", &id, Some(1000)).unwrap();
        api.subscribe(USER, ":1.5", &id).unwrap();
        api.subscribe(USER, ":1.6", &id).unwrap();
        api.unsubscribe(USER, ":1.6", &id).unwrap();
        api.close_prompt(on_peer(1000, ":1.1"), &id).unwrap();
        let notes = api.take_closures();
        assert_eq!(
            notes,
            vec![Notification {
                peer: Peer(":1.5".to_string()),
                signal: "Closed",
                prompt_id: id.clone(),
                values: vec![],
            }]
        );
        assert!(api.take_closures().is_empty());
    }

    #[test]
    fn unsubscribe_checks_its_arguments_like_subscribe() {
        let mut api = Api::new(Config::new(vec![]));
        let id = pid("p1");
        api.open_prompt(USER, &id, Some(1000)).unwrap();
        assert_eq!(
            api.unsubscribe(
                Caller {
                    uid: None,
                    peer: None
                },
                ":1.5",
                &id
            ),
            Err(ApiError::Denied)
        );
        assert_eq!(
            api.unsubscribe(USER, "not-a-unique-name", &id),
            Err(ApiError::InvalidArgument)
        );
        assert_eq!(
            api.unsubscribe(USER, ":1.5", "not a prompt id"),
            Err(ApiError::InvalidArgument)
        );
    }

    #[test]
    fn a_refusal_records_the_callers_bus_name() {
        let (api, recorder) = audited_api(Config::new(vec![]));
        let named = Caller {
            uid: Some(1000),
            peer: PeerName::new(":1.42"),
        };
        // An unknown prompt is refused as `Denied`, whoever asks.
        assert_eq!(api.get_state(named, &pid("unknown")), Err(ApiError::Denied));
        assert_eq!(api.get_state(USER, &pid("unknown")), Err(ApiError::Denied));
        assert_eq!(
            recorder.events(),
            vec![
                Event::denied(Some(1000)).with_peer(PeerName::new(":1.42")),
                Event::denied(Some(1000)),
            ]
        );
        assert!(recorder.events()[1]
            .fields()
            .iter()
            .all(|(n, _)| *n != "LH_PEER"));
    }

    #[test]
    fn refused_call_is_audited_with_uid_and_reason() {
        let mut config = Config::new(vec![]);
        config.max_prompts_per_reporter = 1;
        let (mut api, recorder) = audited_api(config);
        let no_uid = Caller {
            uid: None,
            peer: None,
        };

        assert_eq!(
            api.open_prompt(no_uid, &pid("a"), None),
            Err(ApiError::Denied)
        );
        assert_eq!(recorder.events(), vec![Event::denied(None)]);

        api.open_prompt(USER, &pid("a"), Some(1000)).unwrap();
        let other = Caller {
            uid: Some(1001),
            peer: None,
        };
        assert_eq!(api.get_state(other, &pid("a")), Err(ApiError::Denied));
        assert_eq!(recorder.events().last(), Some(&Event::denied(Some(1001))));

        assert_eq!(
            api.open_prompt(USER, &pid("b"), Some(1000)),
            Err(ApiError::LimitReached)
        );
        assert_eq!(
            recorder.events().last(),
            Some(&Event::limit_reached(Some(1000)))
        );

        assert_eq!(
            api.open_prompt(USER, "x", None),
            Err(ApiError::InvalidArgument)
        );
        assert_eq!(
            recorder.events().last(),
            Some(&Event::invalid_argument(Some(1000)))
        );
        assert_eq!(recorder.events().len(), 4);
    }

    #[test]
    fn successful_calls_are_not_audited() {
        let (mut api, recorder) = audited_api(Config::new(vec![]));
        let id = pid("a");

        api.open_prompt(USER, &id, Some(1000)).unwrap();
        api.report_state(USER, &id, "State", &["idle"]).unwrap();
        api.get_state(USER, &id).unwrap();
        api.subscribe(USER, ":1.7", &id).unwrap();
        api.close_prompt(USER, &id).unwrap();

        assert!(recorder.events().is_empty());
    }

    #[test]
    fn user_policy_change_is_audited_without_its_text() {
        let tmp = crate::private_tempdir();
        let (api, recorder) = audited_api(Config::new(vec![]));
        let mut api = api.with_user_policy_store(Some(UserPolicyStore::new(tmp.path())));
        let marker = "MARKER".repeat(3);
        let text = format!("# {marker}\n[methods]\nbiometrics_allowed = false\n");

        api.set_user_policy(USER, &text).unwrap();
        api.set_user_policy(USER, "").unwrap();
        assert_eq!(
            recorder.events(),
            vec![
                Event::user_policy_set(1000),
                Event::user_policy_removed(1000)
            ]
        );

        assert!(matches!(
            api.set_user_policy(USER, "invalid = toml"),
            Err(ApiError::InvalidPolicy(_))
        ));
        assert_eq!(
            recorder.events().last(),
            Some(&Event::invalid_argument(Some(1000)))
        );
        assert_eq!(recorder.events().len(), 3);

        for event in recorder.events() {
            for (_, value) in event.fields() {
                assert!(!value.contains(&marker));
                assert!(value.len() <= 64);
            }
        }
    }

    #[test]
    fn audit_events_are_rate_limited_per_uid() {
        let (mut api, recorder) = audited_api(Config::new(vec![]));
        let other = Caller {
            uid: Some(1001),
            peer: None,
        };

        for _ in 0..20 {
            let _ = api.open_prompt(USER, "x", None);
        }
        let _ = api.open_prompt(other, "x", None);

        let events = recorder.events();
        let count = |event: Event| events.iter().filter(|e| **e == event).count();
        assert_eq!(count(Event::invalid_argument(Some(1000))), 5);
        assert_eq!(count(Event::invalid_argument(Some(1001))), 1);

        let no_uid = Caller {
            uid: None,
            peer: None,
        };
        for _ in 0..20 {
            let _ = api.open_prompt(no_uid, "x", None);
        }
        let denied = recorder
            .events()
            .iter()
            .filter(|e| **e == Event::denied(None))
            .count();
        assert_eq!(denied, 20);
    }

    #[test]
    fn a_journal_that_cannot_be_written_does_not_change_the_answer() {
        let tmp = crate::private_tempdir();
        let audit = Audit::new(Box::new(crate::audit::JournalSink::at(
            "/nonexistent/journal",
        )));
        let mut api = Api::new(Config::new(vec![]))
            .with_user_policy_store(Some(UserPolicyStore::new(tmp.path())))
            .with_audit(audit);

        assert_eq!(
            api.open_prompt(
                Caller {
                    uid: None,
                    peer: None
                },
                &pid("a"),
                None
            ),
            Err(ApiError::Denied)
        );
        let text = "[methods]\nbiometrics_allowed = false\n";
        assert_eq!(api.set_user_policy(USER, text), Ok(()));
        assert_eq!(api.get_user_policy(USER).unwrap(), text);
    }

    #[test]
    fn the_passkey_prompt_is_announced_only_to_the_key_owner() {
        let mut api = Api::new(Config::new(vec![990]));
        api.watch_prompts(on_peer(1000, ":1.9"), ":1.9").unwrap();
        api.watch_prompts(on_peer(1001, ":1.8"), ":1.8").unwrap();
        api.watch_prompts(on_peer(990, ":1.7"), ":1.7").unwrap();
        let (id, notes) = api.open_agent_prompt(1000, 7).unwrap();
        assert!(PromptId::parse(id.as_str()).is_some());
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(notes[0].peer, Peer(":1.9".into()));
        assert_eq!(notes[0].signal, "PromptStarted");
        assert_eq!(notes[0].values, [PASSKEY_PROMPT]);
        // The owner reads it; another user and a prompt host do not.
        assert!(api.get_state(on_peer(1000, ":1.9"), id.as_str()).is_ok());
        for other in [on_peer(1001, ":1.8"), on_peer(990, ":1.7")] {
            assert_eq!(
                api.get_state(other, id.as_str()).err(),
                Some(ApiError::Denied)
            );
        }
    }

    #[test]
    fn no_process_can_report_on_or_close_a_passkey_prompt() {
        let mut api = Api::new(Config::new(vec![]));
        let (id, _) = api.open_agent_prompt(1000, 7).unwrap();
        for caller in [on_peer(1000, ":1.9"), on_peer(0, ":1.1")] {
            assert_eq!(
                api.report_state(caller, id.as_str(), "State", &["scanning"])
                    .err(),
                Some(ApiError::Denied)
            );
            assert_eq!(api.close_prompt(caller, id.as_str()), Err(ApiError::Denied));
        }
        // Nor can a process of the owner take its place by opening it again.
        assert!(api
            .open_prompt_from(on_peer(1000, ":1.9"), ":1.9", id.as_str(), Some(1000))
            .is_err());
    }

    #[test]
    fn a_passkey_prompt_closes_when_its_request_ends() {
        let mut api = Api::new(Config::new(vec![]));
        let (id, _) = api.open_agent_prompt(1000, 7).unwrap();
        api.subscribe(on_peer(1000, ":1.9"), ":1.9", id.as_str())
            .unwrap();
        api.close_agent_prompt(1000, &id);
        let closed = api.take_closures();
        assert_eq!(closed.len(), 1, "{closed:?}");
        assert_eq!(closed[0].signal, "Closed");
        assert_eq!(closed[0].peer, Peer(":1.9".into()));
        assert_eq!(
            api.get_state(on_peer(1000, ":1.9"), id.as_str()).err(),
            Some(ApiError::Denied)
        );
        // Closing again, or a prompt of the owner's own process, does nothing.
        api.close_agent_prompt(1000, &id);
        let own = prompt("own");
        api.open_prompt_from(on_peer(1000, ":1.9"), ":1.9", &own, Some(1000))
            .unwrap();
        api.close_agent_prompt(1000, &PromptId::parse(&own).unwrap());
        assert!(api.get_state(on_peer(1000, ":1.9"), &own).is_ok());
    }

    #[test]
    fn a_squatted_passkey_prompt_fails_closed() {
        let mut api = Api::new(Config::new(vec![]));
        let id = PromptId::derive(linuxhello_dbus::CTAP_ACCOUNT, "1000", "7");
        api.open_prompt_from(on_peer(1000, ":1.9"), ":1.9", id.as_str(), Some(1000))
            .unwrap();
        assert_eq!(api.open_agent_prompt(1000, 7).err(), Some(ApiError::Denied));
    }
}
