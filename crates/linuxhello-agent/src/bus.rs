//! The Agent's D-Bus glue: serves the state API of ADR-0014 on a bus connection.
//!
//! This is the thin layer between the bus and [`Api`]. It asks the bus for the sender's
//! credentials (`GetConnectionCredentials`), once per connection ([`credentials`]), and passes the
//! uid it got, or none, to the request layer; it never takes a uid from a message. A subscriber is the calling connection
//! itself, named by its unique bus name from the message header, so nobody can subscribe
//! someone else. Every member takes the interface as shared; the state is behind a lock of the
//! Agent's own that no member holds while it waits (on the bus, fprintd or logind), so one slow
//! call holds up no other (R-20, #362). Notifications are sent as unicast signals to exactly the peers the request layer
//! names; the Agent emits no broadcast signal.
//!
//! The members are the Rust method names in PascalCase: `OpenPrompt`, `ReportState`, `GetState`,
//! `Subscribe`, `ClosePrompt`, `GetCapabilities`, `GetEffectivePolicy`, `GetPinRules`, `GetStatus`, `GetStatusDetails`, `GetPromptStatus`, `ExpectPin`, and the signals `MethodsAvailable`, `ActiveMethods`, `State` and
//! `Result` of `linuxhello_dbus::SIGNALS`. A refusal is a D-Bus error of the closed set
//! `linuxhello_dbus::ERRORS` under `io.github.LinuxHello.Error` ([`AgentError`]): `Denied`,
//! `LimitReached`, `InvalidArgument`, `InvalidPolicy`, `Unavailable` or `Damaged`.
//!
//! Security properties: `signals_reach_only_the_subscribed_peer` (P-05, over a real bus) and
//! `caller_without_peer_credentials_is_refused` (P-02, in the request layer).
//!
//! C4 component: `dbusApi` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

use futures_lite::StreamExt;
use linuxhello_dbus::{
    ctap_status, AuthMethod, MethodOutcome, PromptId, PromptReason, PromptResult, SignInPart,
    AGENT_BUS_NAME, AGENT_INTERFACE, AGENT_OBJECT_PATH, CAPABILITIES, FINGERPRINT_STARTING,
    INTERFACE_VERSION, SIGNAL_CTAP_STATUS,
};
use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::time::Instant;

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use zbus::fdo;
use zbus::message::Header;
use zbus::names::{BusName, UniqueName};
use zbus::{connection, interface, Connection};

use crate::api::{
    Api, ApiError, Caller, KeyAnswer, Notification, PasswordWaits, PeerName, PinStart, ResetStart,
};
use crate::audit::{Action, Audit, Event};
use crate::credindex::{CredentialIndex, IndexError};
use crate::methods::after_pin::{after_the_pin, PinTyped, QUICK_ANSWER};
use crate::methods::face::FaceHelper;
use crate::methods::fingerprint::{Fprintd, FINGERS};
use crate::methods::pin::enrol::{
    run_change, run_check, run_set, run_set_passkey_file, CheckJob, Job, PasskeyFiles, PinEnrolment,
};
use crate::methods::pin::{opens_window, pause_of, KeyProbe, PinInbox, PinVerifier};
use crate::orchestrator::{methods_of_part, Cancel, Method, MethodEnd, Orchestrator, Reporter};
use crate::passkey::window::question::{run_page_check, PageSeat, Question};
use crate::passkey::window::{pin_target, Desk, Reader, Waiting, WindowUnit};
use crate::passkey::NoGesture;
use crate::passkeylist::{Listed, LockWatch, Locks};
use crate::pinlock::service::{wall_clock_seconds, PinLockService};
use crate::pinlock::{EarlyEnd, Pause};
use crate::pinsocket::{PinSocket, PinTarget, Process};
use crate::policy::schema::parse_layer;
use crate::policy::user_store::{UserPolicyStore, MAX_POLICY_BYTES};
use crate::promptpeer::PromptPeer;
use crate::state::{Config, Outcome, Update};
use crate::unlock::open::Openings;
use crate::vkey::KeyHolders;
use ctap::{admit, check_params, Command, CtapBackend, Fields, NoProvider, Pending};

pub mod credentials;
pub mod ctap;
pub mod logind;
pub mod polkit;
pub mod systemd;

use credentials::{CallerCache, Credentials};
use logind::{needs_local_seat, Locality, SessionProbe};
use polkit::{Answer, Polkit, END_PIN_LOCK_ACTION, RESET_ACTION, SET_FIRST_PIN_ACTION};

/// How long an authentication may take before it fails with `timeout`.
const AUTH_DEADLINE: Duration = Duration::from_secs(60);

/// Makes the methods an authentication runs: for the user being authenticated, the prompt the PIN
/// is announced for, and the prompt's context (`login`, `unlock`, `sudo` or `session`), which says
/// whether a right PIN opens the user's unlock window (ADR-0029). The default makes no method, and
/// every authentication then fails at once with no methods offered.
pub type MethodFactory = Arc<dyn Fn(u32, &PinTarget, &str) -> Vec<Box<dyn Method>> + Send + Sync>;

/// A report of the orchestrator for the prompt that `uid` opened, on its way to the state store.
pub struct AgentUpdate {
    /// The user who opened the prompt, which keys it in the store.
    uid: u32,
    /// The prompt.
    prompt: PromptId,
    /// The job that reports: the report is dropped unless it is the prompt's current job (R-21).
    generation: u64,
    /// What happened.
    update: Update,
}

/// The reporter of an authentication: sends every update to the bus thread, which applies it.
struct ChannelReporter {
    /// Where the updates go.
    updates: Sender<AgentUpdate>,
    /// The user who opened the prompt.
    uid: u32,
    /// The prompt.
    prompt: PromptId,
    /// The job that reports.
    generation: u64,
}

impl Reporter for ChannelReporter {
    fn report(&mut self, update: Update) {
        let _ = self.updates.send(AgentUpdate {
            uid: self.uid,
            prompt: self.prompt.clone(),
            generation: self.generation,
            update,
        });
    }
}

/// Passes on what the job of an attempt reports that is for somebody at the unlocked screen, such as one for `sudo`,
/// and lets no success pass once the screen was locked, nor a finger or a face when the person is not there any more.
/// The check before the methods start says only how it was then
/// (`a_match_counts_only_while_the_person_is_still_at_the_unlocked_screen`).
struct AtTheScreen<'a, R> {
    /// What passes them on.
    inner: &'a mut R,
    /// Whether the screen was locked since the attempt began.
    was_locked: &'a (dyn Fn() -> bool + Sync),
    /// Whether the person, and the program that asks, are there now.
    is_there: &'a (dyn Fn() -> bool + Sync),
    /// Whether every method needs the person there, the PIN too.
    also_the_pin: bool,
    /// Whether a finger or a face matched.
    matched: bool,
}

impl<R: Reporter> Reporter for AtTheScreen<'_, R> {
    fn report(&mut self, update: Update) {
        let update = match update {
            Update::MethodEnded(method, MethodOutcome::Matched, ..)
                if method != AuthMethod::Pin =>
            {
                self.matched = true;
                update
            }
            Update::Result(outcome) => Update::Result(self.judged(outcome)),
            other => other,
        };
        self.inner.report(update);
    }
}

impl<R> AtTheScreen<'_, R> {
    /// The result that counts. An attempt that a lock ended has failed and was not given up, so that `sudo` asks again
    /// and does not go on to the account password.
    fn judged(&self, outcome: Outcome) -> Outcome {
        let success = outcome.result == PromptResult::Success;
        let ended_by_a_lock = matches!(
            outcome.result,
            PromptResult::Success | PromptResult::Cancelled
        ) && (self.was_locked)();
        if ended_by_a_lock || success && (self.matched || self.also_the_pin) && !(self.is_there)() {
            return Outcome::new(PromptResult::Failure);
        }
        outcome
    }
}

/// The Agent's state API as a D-Bus object.
pub struct AgentService {
    /// The request layer that decides every call. Shared with the job of `SetUserPolicy`, which
    /// stores the layer only after the PIN was checked on a thread of its own.
    api: Arc<Mutex<Api>>,
    /// When the service was made: the origin of the time the store's prompts are aged by.
    started: Instant,
    /// The PIN socket that `ExpectPin` announces a PIN to, when the Agent has one.
    pin_socket: Option<Arc<PinSocket>>,
    /// Where the PIN socket hands PINs to `SetPin` and `ChangePin`, and what they call.
    pin_change: Option<PinChange>,
    /// The PIN lock, which `ChangePin` counts a wrong current PIN in.
    lock: Option<Arc<PinLockService>>,
    /// What checks the caller's PIN before `SetUserPolicy` stores a layer; without it
    /// `SetUserPolicy` is `Unavailable`.
    pin_verifier: Option<Arc<dyn PinVerifier>>,
    /// What makes and opens a person's passkey file; without it `SetPasskeyFile` is `Unavailable`.
    passkey_files: Option<Arc<dyn PasskeyFiles>>,
    /// Makes the methods that an authentication runs, for the user being authenticated.
    methods: MethodFactory,
    /// How long an authentication may take before it fails with `timeout`.
    auth_deadline: Duration,
    /// Where the orchestrator's reports go, to be applied to the state store on the bus thread;
    /// `None` until the service is served.
    updates: Option<Sender<AgentUpdate>>,
    /// What `ListFingerprints` and `DeleteFingerprint` use; without it they are `Unavailable`.
    fingerprints: Option<Fingerprints>,
    /// What the face calls use; without it they are `Unavailable`.
    faces: Option<Faces>,
    /// What `Reset` asks before it resets a user's own enrolment; without it `Reset` is
    /// `Unavailable` for anyone but root.
    polkit: Option<Polkit>,
    /// The users' lists of passkeys, which `Reset` deletes from; `None` when the Agent keeps none.
    credential_index: Option<Arc<CredentialIndex>>,
    /// What says where the caller of a `sudo` or `session` prompt is, before a sensor starts
    /// (ADR-0023, amendment of 2026-11-23). Without it nothing is asked and nothing is refused:
    /// that is for a service that is embedded in a test; the Agent's own `main` always sets it.
    session_probe: Option<Arc<dyn SessionProbe>>,
    /// What tells whether the PIN was typed since the machine started, and opens the unlock window after a
    /// match (ADR-0029, amendment of 2026-12-28).
    openings: Option<Openings>,
    /// The callers' credentials, asked of the bus once per connection and dropped when it leaves
    /// (`credentials_are_looked_up_once_per_connection`, R-20, #362).
    callers: CallerCache,
    /// The uid of the account `linuxhello-ctap`, the only caller of the `Ctap*` members
    /// (ADR-0033, decision 2); without it every `Ctap*` call is `Denied`.
    ctap_account: Option<u32>,
    /// Which users' keys the Agent holds now (ADR-0033, decision 3); without it every `Ctap*`
    /// request is `Denied`.
    key_holders: Option<Arc<dyn KeyHolders>>,
    /// What answers an admitted CTAP2 request.
    ctap_backend: Arc<dyn CtapBackend>,
    /// The CTAP2 requests in flight, one per key.
    ctap_pending: Pending,
    /// What the prompt window's calls use; without it every such call is `Denied`.
    prompt_window: Option<PromptWindow>,
}

/// What a [`WindowCheck`] answers, once the bus and systemd have.
pub type Checked = Pin<Box<dyn Future<Output = PromptPeer> + Send>>;

/// Asks what a live caller is, given the users whose request waits; production asks systemd
/// ([`systemd::window_check`]).
pub type WindowCheck =
    Arc<dyn Fn(Connection, UniqueName<'static>, BTreeSet<u32>) -> Checked + Send + Sync>;

/// What the calls of the prompt window need, and a page that asks for the PIN there (ADR-0034, point 3 and the
/// amendment of 2026-12-29; #639, #877).
#[derive(Clone)]
pub struct PromptWindow {
    /// The requests that wait for a window, shared with the presence check that puts them there.
    pub desk: Arc<Desk>,
    /// What tells the Agent's own window from any other caller, asked at every call.
    pub check: WindowCheck,
    /// Starts and stops the window for a page's question.
    pub unit: Arc<dyn WindowUnit>,
}

/// The management of enrolled fingers for the settings page (ADR-0027, point 2).
#[derive(Clone)]
pub struct Fingerprints {
    /// The fingerprint service.
    pub fprintd: Fprintd,
    /// The account name of a uid, for which `fprintd` claims the reader; `None` for a uid
    /// without one.
    pub username_of: Arc<dyn Fn(u32) -> Option<String> + Send + Sync>,
    /// What checks the person's PIN before `EnrolFingerprint` adds a finger.
    pub verifier: Arc<dyn PinVerifier>,
}

/// The management of the face for the settings page (ADR-0027, point 3; #315).
#[derive(Clone)]
pub struct Faces {
    /// The face helper, which runs Howdy.
    pub helper: FaceHelper,
    /// The account name of a uid, which the helper is asked about; `None` for a uid without one.
    pub username_of: Arc<dyn Fn(u32) -> Option<String> + Send + Sync>,
    /// What checks the person's PIN before `EnrolFace` records a face.
    pub verifier: Arc<dyn PinVerifier>,
    /// Whether the policy of a uid lets only an infrared camera count
    /// (`methods.face_requires_ir`, #141).
    pub infrared_required: Arc<dyn Fn(u32) -> bool + Send + Sync>,
}

impl AgentService {
    /// A service over an empty state store with the given settings.
    pub fn new(config: Config) -> Self {
        Self {
            api: Arc::new(Mutex::new(Api::new(config))),
            started: Instant::now(),
            pin_socket: None,
            pin_change: None,
            lock: None,
            pin_verifier: None,
            passkey_files: None,
            methods: Arc::new(|_, _, _| Vec::new()),
            auth_deadline: AUTH_DEADLINE,
            updates: None,
            fingerprints: None,
            faces: None,
            polkit: None,
            credential_index: None,
            session_probe: None,
            openings: None,
            callers: CallerCache::new(),
            ctap_account: None,
            key_holders: None,
            ctap_backend: Arc::new(NoProvider),
            ctap_pending: Pending::default(),
            prompt_window: None,
        }
    }

    /// Refuses a `Ctap*` call unless the caller is the helper's account and the Agent holds the
    /// key of `uid` (ADR-0033, decisions 2 and 3).
    fn admit_ctap(&self, caller: &Caller, uid: u32) -> Result<(), AgentError> {
        admit(
            caller.uid,
            self.ctap_account,
            uid,
            self.key_holders.as_deref(),
        )
        .map_err(to_bus)
    }

    /// The waiting request of the caller, when the caller is the prompt window the Agent started
    /// for it. Everyone else gets the one refusal `Denied`, whether a request waits or not
    /// (`only_the_agents_own_window_reads_the_waiting_request`).
    async fn window_request(
        &self,
        header: &Header<'_>,
        connection: &Connection,
    ) -> (Caller, Result<(Arc<Desk>, u32, Waiting), ApiError>) {
        self.window_asks(header, connection, Desk::waiting).await
    }

    /// The same for the question of a settings page
    /// (`a_page_asks_and_only_the_window_gets_the_question`).
    async fn window_question(
        &self,
        header: &Header<'_>,
        connection: &Connection,
    ) -> (Caller, Result<(Arc<Desk>, u32, Question), ApiError>) {
        self.window_asks(header, connection, Desk::question).await
    }

    /// What `read` finds on the desk for the caller, when the caller is the Agent's own window.
    async fn window_asks<T>(
        &self,
        header: &Header<'_>,
        connection: &Connection,
        read: fn(&Desk, u32) -> Option<T>,
    ) -> (Caller, Result<(Arc<Desk>, u32, T), ApiError>) {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (Some(uid), Some(sender), Some(window)) =
            (caller.uid, header.sender(), self.prompt_window.clone())
        else {
            return (caller, Err(ApiError::Denied));
        };
        let sender = sender.to_owned();
        let peer = (window.check)(connection.clone(), sender, window.desk.waiting_uids()).await;
        let found = match peer {
            PromptPeer::Refused => None,
            // None of the calls is presence, so a window that is not pinned may make them all: the
            // TPM checks the PIN it sends.
            PromptPeer::Unpinned | PromptPeer::Pinned => read(&window.desk, uid),
        };
        let found = found.map(|waiting| (window.desk, uid, waiting));
        (caller, found.ok_or(ApiError::Denied))
    }

    /// Serves one CTAP2 request that waits for the user: admits it, checks its fields, and runs it
    /// off the bus thread until it is answered, cancelled or out of time (ADR-0033, decisions 2 to
    /// 6). `CtapStatus` goes to the caller alone when the back end says the request waits.
    async fn ctap_request(
        &self,
        command: Command,
        uid: u32,
        request: u32,
        params: Fields,
        sender: Option<UniqueName<'static>>,
        connection: &Connection,
    ) -> Result<ctap::Answer, AgentError> {
        let caller = caller_of(connection, sender.as_ref(), &self.callers).await;
        self.admit_ctap(&caller, uid)?;
        check_params(command, &params).map_err(to_bus)?;
        let backend = Arc::clone(&self.ctap_backend);
        let pending = self.ctap_pending.clone();
        let api = Arc::clone(&self.api);
        // The prompt of this request once it waits for the user, and whether it could not be
        // opened (#568).
        let opened: Arc<Mutex<(Option<PromptId>, bool)>> = Arc::new(Mutex::new((None, false)));
        let slot = Arc::clone(&opened);
        let bus = connection.clone();
        let peer = sender.map(|name| name.to_string());
        let answer = off_thread_counted(&CTAP_REQUESTS, move || {
            pending.run(uid, request, move |cancel| {
                let waiting = || {
                    let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
                    if slot.0.is_none() && !slot.1 {
                        // The prompt shows in the key owner's session and nowhere else
                        // (ADR-0025, decision 6); `uid` is the owner `admit` accepted.
                        let opening = api
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .open_agent_prompt(uid, request);
                        match opening {
                            Ok((prompt, notes)) => {
                                slot.0 = Some(prompt);
                                for note in &notes {
                                    futures_lite::future::block_on(send(&bus, note));
                                }
                            }
                            Err(_) => {
                                // Fail closed: no request waits for the user without a prompt.
                                slot.1 = true;
                                cancel.fire();
                                return;
                            }
                        }
                    }
                    drop(slot);
                    let _ = futures_lite::future::block_on(bus.emit_signal(
                        peer.as_deref(),
                        AGENT_OBJECT_PATH,
                        AGENT_INTERFACE,
                        SIGNAL_CTAP_STATUS,
                        &(request, ctap_status::WAITS_FOR_USER),
                    ));
                };
                backend.answer(command, uid, &params, cancel, &waiting)
            })
        })
        .await;
        let (prompt, failed) =
            std::mem::take(&mut *opened.lock().unwrap_or_else(PoisonError::into_inner));
        if let Some(prompt) = prompt {
            self.api().close_agent_prompt(uid, &prompt);
            self.flush(connection).await;
        }
        if failed {
            return Err(to_bus(ApiError::Unavailable));
        }
        answer
            .ok_or_else(|| to_bus(ApiError::Unavailable))?
            .map_err(to_bus)
    }

    /// The fingerprint management and the account name of `caller`, for the finger calls.
    fn fingerprints_of(&self, caller: &Caller) -> Result<(Fingerprints, String), AgentError> {
        let uid = caller.uid.ok_or_else(|| to_bus(ApiError::Denied))?;
        let fingerprints = self
            .fingerprints
            .clone()
            .ok_or_else(|| to_bus(ApiError::Unavailable))?;
        let username =
            (fingerprints.username_of)(uid).ok_or_else(|| to_bus(ApiError::Unavailable))?;
        Ok((fingerprints, username))
    }

    /// The face management and the account name of `caller`, for the face calls.
    fn faces_of(&self, caller: &Caller) -> Result<(Faces, String), AgentError> {
        let uid = caller.uid.ok_or_else(|| to_bus(ApiError::Denied))?;
        let faces = self
            .faces
            .clone()
            .ok_or_else(|| to_bus(ApiError::Unavailable))?;
        let username = (faces.username_of)(uid).ok_or_else(|| to_bus(ApiError::Unavailable))?;
        Ok((faces, username))
    }

    /// The request layer and its state. The Agent's own lock, not the bus interface's: it is held
    /// only while the state is read or changed, never while the Agent waits on the bus, a sensor or
    /// fprintd, so a slow call holds up no other call (`a_slow_fprintd_does_not_hold_up_other_calls`,
    /// R-20, #362). A panic while it was held is a panic in the request layer, which changes the
    /// state only by whole steps; the state is used as it is.
    fn api(&self) -> MutexGuard<'_, Api> {
        self.api.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the PIN key of `uid` still loads and what the TPM has counted, asked of the key probe on a thread of its own and
    /// never under the state lock, so that a slow TPM provider holds up no other call
    /// (`a_slow_key_probe_does_not_hold_up_other_calls`, R-20, #362). `None`, "nobody can tell",
    /// without a uid or a probe, or when [`MAX_PROBES`] are already being asked.
    async fn key_answer(&self, uid: Option<u32>) -> KeyAnswer {
        let (Some(uid), Some(probe)) = (uid, self.api().key_probe()) else {
            return KeyAnswer::Known {
                loads: None,
                limits: None,
                software: None,
            };
        };
        let (loads, limits, software) = off_thread(move || {
            (
                probe.key_loads(uid),
                probe.tpm_limits(),
                probe.software_tpm(),
            )
        })
        .await
        .unwrap_or_default();
        KeyAnswer::Known {
            loads,
            limits,
            software,
        }
    }

    /// Sends the `Closed` signal for every prompt that closed since the last call, to the peers
    /// that were subscribed to it and to nobody else.
    async fn flush(&self, connection: &Connection) {
        let notes = self.api().take_closures();
        for note in &notes {
            send(connection, note).await;
        }
    }

    /// Moves the Agent's clock forward and closes the prompts that have had no report for too
    /// long, before a call changes state, and tells their subscribers at once: a prompt closed
    /// here is never left unannounced until some later call flushes
    /// (`a_stale_prompt_closed_by_any_state_changing_call_is_announced_at_once`, R-20, #362).
    async fn tick(&self, connection: &Connection) {
        self.api().advance(self.started.elapsed());
        self.flush(connection).await;
    }

    /// A service with a user policy store.
    pub fn with_user_policy_store(config: Config, user_policies: Option<UserPolicyStore>) -> Self {
        Self::with_audit(config, user_policies, Audit::none())
    }

    /// A service with a user policy store that records its refusals and policy changes in
    /// `audit`.
    pub fn with_audit(
        config: Config,
        user_policies: Option<UserPolicyStore>,
        audit: Audit,
    ) -> Self {
        Self {
            api: Arc::new(Mutex::new(
                Api::new(config)
                    .with_user_policy_store(user_policies)
                    .with_audit(audit),
            )),
            started: Instant::now(),
            pin_socket: None,
            pin_change: None,
            lock: None,
            pin_verifier: None,
            passkey_files: None,
            methods: Arc::new(|_, _, _| Vec::new()),
            auth_deadline: AUTH_DEADLINE,
            updates: None,
            fingerprints: None,
            faces: None,
            polkit: None,
            credential_index: None,
            session_probe: None,
            openings: None,
            callers: CallerCache::new(),
            ctap_account: None,
            key_holders: None,
            ctap_backend: Arc::new(NoProvider),
            ctap_pending: Pending::default(),
            prompt_window: None,
        }
    }

    /// The same service with the PIN lock that `GetStatus` reads.
    #[must_use]
    pub fn with_pin_lock(self, pin_lock: Option<Arc<PinLockService>>) -> Self {
        Self {
            lock: pin_lock.clone(),
            api: rebuilt(self.api, |api| api.with_shared_pin_lock(pin_lock)),
            ..self
        }
    }

    /// Starts `work` on a thread of its own, or ends the job of `prompt` as a failure and says
    /// "unavailable" when the system refuses a thread: the job's entry in the state is removed, so
    /// the prompt does not stay "running" and the Agent does not panic (R-05, #348;
    /// refusing a thread is not provoked by a test).
    fn spawn_job(
        &self,
        prompt: &PromptId,
        opener: u32,
        work: impl FnOnce() + Send + 'static,
    ) -> Result<(), AgentError> {
        match std::thread::Builder::new()
            .name("linuxhello-job".into())
            .spawn(work)
        {
            Ok(_) => Ok(()),
            Err(_) => Err(self.end_unwaited(prompt, opener)),
        }
    }

    /// Ends a job that could not be given a wait for its prompt, because that prompt already has
    /// one: the prompt must not stay "running" (the way `Authenticate` ends without an updates
    /// channel), and the caller is told the service cannot do it now.
    fn end_unwaited(&self, prompt: &PromptId, opener: u32) -> AgentError {
        let mut api = self.api();
        api.close_round(opener, prompt);
        api.agent_report(
            opener,
            prompt,
            Update::Result(Outcome::new(PromptResult::Failure)),
        );
        drop(api);
        to_bus(ApiError::Unavailable)
    }

    /// The users' lists of passkeys; "unavailable" when the Agent keeps none.
    fn index(&self) -> Result<Arc<CredentialIndex>, AgentError> {
        self.credential_index
            .clone()
            .ok_or_else(|| to_bus(ApiError::Unavailable))
    }

    /// Starts a job that asks for the caller's PIN and, only after the right one, does `work`: on the
    /// caller's own prompt, for the caller's own user, as `ChangePin` does. Returns at once; the end is the
    /// prompt's `Result`: `success` when `work` says so, `failure` when not or when the PIN was wrong.
    fn start_after_pin(
        &self,
        caller: Caller,
        prompt_id: &str,
        action: Action,
        work: impl FnOnce(&PinStart) -> bool + Send + 'static,
    ) -> Result<(), AgentError> {
        let verifier = self
            .pin_verifier
            .clone()
            .ok_or_else(|| to_bus(ApiError::Unavailable))?;
        self.start_change(caller, prompt_id, action, verifier, move |start, _| {
            Outcome::new(if work(start) {
                PromptResult::Success
            } else {
                PromptResult::Failure
            })
        })
    }

    /// The same, where `work` says how the job ends and may report steps. No PIN is asked when a round that
    /// covers `action` is open on this prompt (ADR-0027, amendment of 2026-12-28;
    /// `in_an_open_round_no_change_asks_for_the_pin`).
    fn start_change(
        &self,
        caller: Caller,
        prompt_id: &str,
        action: Action,
        verifier: Arc<dyn PinVerifier>,
        work: impl FnOnce(&PinStart, &Sender<AgentUpdate>) -> Outcome + Send + 'static,
    ) -> Result<(), AgentError> {
        let (Some(pin_change), Some(lock), Some(updates)) = (
            self.pin_change.clone(),
            self.lock.clone(),
            self.updates.clone(),
        ) else {
            return Err(to_bus(ApiError::Unavailable));
        };
        let has_pin = caller
            .uid
            .is_some_and(|uid| pin_change.enrolment.has_pin(uid));
        // The same checks as `ChangePin`: the caller's own prompt, a PIN set, one job at a time.
        let (start, in_round) = self
            .api()
            .begin_change(caller, prompt_id, has_pin, action)
            .map_err(to_bus)?;
        // Registered before the call returns, so that a PIN sent right after it is not lost. It
        // waits for the PINs announced for this prompt and for no other (P-46).
        let wait = if in_round {
            None
        } else {
            let target = PinTarget {
                opener: start.opener_uid,
                prompt: start.prompt.clone(),
            };
            match pin_change.inbox.wait_for_prompt(target) {
                Some(wait) => Some(wait),
                None => return Err(self.end_unwaited(&start.prompt, start.opener_uid)),
            }
        };
        // From here on the page may ask for the PIN in the prompt window (`AskForPin`).
        let seat = self
            .prompt_window
            .as_ref()
            .filter(|_| wait.is_some())
            .map(|window| {
                let target = PinTarget {
                    opener: start.opener_uid,
                    prompt: start.prompt.clone(),
                };
                let (audit, subject) = (self.api().audit_handle(), start.subject);
                PageSeat::take(&window.desk, &window.unit, subject, target)
                    .telling_of_wrong_pins(move || audit.record(Event::wrong_pin(subject, action)))
            });
        let (prompt, opener) = (start.prompt.clone(), start.opener_uid);
        self.spawn_job(&prompt, opener, move || {
            let ran = catch_unwind(AssertUnwindSafe(|| {
                if let Some(wait) = wait {
                    let check = CheckJob {
                        subject: start.subject,
                        wait: PIN_WAIT,
                        lock: &lock,
                        verifier: &*verifier,
                        clock: wall_clock_seconds,
                    };
                    let checked = match seat {
                        Some(seat) => run_page_check(&check, &wait, &start.stop, seat),
                        None => run_check(&check, &wait, &start.stop),
                    };
                    if let Err(outcome) = checked {
                        return outcome;
                    }
                }
                work(&start, &updates)
            }));
            // Whatever went wrong, the prompt must not stay "running" for ever.
            let outcome = ran.unwrap_or_else(|_| Outcome::new(PromptResult::Failure));
            let _ = updates.send(AgentUpdate {
                uid: start.opener_uid,
                prompt: start.prompt,
                generation: start.generation,
                update: Update::Result(outcome),
            });
        })
    }

    /// Starts the job of `SetPin` or `ChangePin` on a thread of its own.
    async fn start_pin_job(
        &self,
        prompt_id: &str,
        change: bool,
        header: &Header<'_>,
        connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (Some(pin_change), Some(lock), Some(updates)) = (
            self.pin_change.clone(),
            self.lock.clone(),
            self.updates.clone(),
        ) else {
            return Err(to_bus(ApiError::Unavailable));
        };
        let has_pin = caller
            .uid
            .is_some_and(|uid| pin_change.enrolment.has_pin(uid));
        let start = self
            .api()
            .begin_pin_change(caller, prompt_id, change, has_pin)
            .map_err(to_bus)?;
        // Registered before the call returns, so that a PIN sent right after it is not lost. It
        // waits for the PINs announced for this prompt and for no other (P-46).
        let Some(wait) = pin_change.inbox.wait_for_prompt(PinTarget {
            opener: start.opener_uid,
            prompt: start.prompt.clone(),
        }) else {
            return Err(self.end_unwaited(&start.prompt, start.opener_uid));
        };
        let (prompt, opener) = (start.prompt.clone(), start.opener_uid);
        let sender = header
            .sender()
            .map(|sender| sender.as_str().to_string())
            .unwrap_or_default();
        let polkit = self.polkit.clone();
        self.spawn_job(&prompt, opener, move || {
            let question = Password {
                needs_polkit: start.opener_uid != 0,
                subject: start.subject,
                waits: &start.waits,
                stop: &start.stop,
            };
            let job = Job {
                subject: start.subject,
                rules: &start.rules,
                hardware_tpm: start.hardware_tpm,
                wait: PIN_WAIT,
                lock: &lock,
                enrolment: &*pin_change.enrolment,
                clock: wall_clock_seconds,
            };
            let ran = catch_unwind(AssertUnwindSafe(|| {
                if change {
                    run_change(&job, &wait, &start.stop)
                } else {
                    run_set(&job, &wait, &start.stop, &|| {
                        confirmed(polkit.as_ref(), &question, &sender, SET_FIRST_PIN_ACTION)
                    })
                }
            }));
            // Before the end is told: whoever hears it may start the next change at once.
            drop(wait);
            // Whatever went wrong, the prompt must not stay "running" for ever.
            let outcome = ran.unwrap_or_else(|_| Outcome::new(PromptResult::Failure));
            let _ = updates.send(AgentUpdate {
                uid: start.opener_uid,
                prompt: start.prompt,
                generation: start.generation,
                update: Update::Result(outcome),
            });
        })
    }

    /// The same service with the PIN socket that `ExpectPin` announces to.
    #[must_use]
    pub fn with_pin_socket(self, pin_socket: Option<Arc<PinSocket>>) -> Self {
        Self { pin_socket, ..self }
    }
}

/// Serves the Agent's state API on the connection that `builder` makes: claims the bus name of
/// ADR-0012 and exports the object at its path. Production uses the system bus
/// (`connection::Builder::system()`); tests use the address of a private bus.
///
/// # Errors
///
/// Any error of the bus connection, of claiming the name, or of exporting the object.
pub async fn serve(builder: connection::Builder<'_>, config: Config) -> zbus::Result<Connection> {
    serve_with(builder, config, None).await
}

/// Serves the Agent's state API with an optional user policy store.
pub async fn serve_with(
    builder: connection::Builder<'_>,
    config: Config,
    user_policies: Option<UserPolicyStore>,
) -> zbus::Result<Connection> {
    serve_with_audit(builder, config, user_policies, Audit::none()).await
}

/// Serves the Agent's state API with an optional user policy store and an audit trail.
pub async fn serve_with_audit(
    builder: connection::Builder<'_>,
    config: Config,
    user_policies: Option<UserPolicyStore>,
    audit: Audit,
) -> zbus::Result<Connection> {
    serve_with_pin_socket(builder, config, user_policies, audit, None).await
}

/// Serves the Agent's state API with an optional user policy store, an audit trail and the PIN
/// socket that `ExpectPin` announces to. Without a socket `ExpectPin` is `Unavailable`.
pub async fn serve_with_pin_socket(
    builder: connection::Builder<'_>,
    config: Config,
    user_policies: Option<UserPolicyStore>,
    audit: Audit,
    pin_socket: Option<Arc<PinSocket>>,
) -> zbus::Result<Connection> {
    serve_with_pin_lock(builder, config, user_policies, audit, pin_socket, None).await
}

/// Serves the Agent's state API with everything the Agent has: a user policy store, an audit
/// trail, the PIN socket and the PIN lock that `GetStatus` reads.
pub async fn serve_with_pin_lock(
    builder: connection::Builder<'_>,
    config: Config,
    user_policies: Option<UserPolicyStore>,
    audit: Audit,
    pin_socket: Option<Arc<PinSocket>>,
    pin_lock: Option<PinLockService>,
) -> zbus::Result<Connection> {
    let extras = Extras {
        audit: Some(audit),
        pin_socket,
        pin_lock: pin_lock.map(Arc::new),
        ..Extras::default()
    };
    serve_with_extras(builder, config, user_policies, extras).await
}

/// What `SetPin` and `ChangePin` need: the inbox the PIN socket fills, and what makes the keys.
#[derive(Clone)]
pub struct PinChange {
    /// Where the PIN socket hands PINs.
    pub inbox: Arc<PinInbox>,
    /// What sets and changes a PIN.
    pub enrolment: Arc<dyn PinEnrolment>,
}

/// How long `SetPin` and `ChangePin` wait for each PIN after the call: the socket's own window and
/// a margin for the client to send it.
const PIN_WAIT: Duration = Duration::from_secs(60);

/// What the Agent has besides its configuration and its policy store.
#[derive(Default)]
pub struct Extras {
    /// The audit trail of refusals and policy changes.
    pub audit: Option<Audit>,
    /// The PIN socket that `ExpectPin` announces a PIN to.
    pub pin_socket: Option<Arc<PinSocket>>,
    /// The PIN lock that `GetStatus` reads.
    pub pin_lock: Option<Arc<PinLockService>>,
    /// What `SetPin` and `ChangePin` use; without it they are `Unavailable`.
    pub pin_change: Option<PinChange>,
    /// What says whether a user's PIN key is still in the TPM, for `GetStatus` (`tpm-cleared`).
    pub key_probe: Option<Arc<dyn KeyProbe>>,
    /// What makes and opens a person's passkey file; without it `SetPasskeyFile` is `Unavailable`.
    pub passkey_files: Option<Arc<dyn PasskeyFiles>>,
    /// Makes the methods an authentication runs; none by default.
    pub methods: Option<MethodFactory>,
    /// The uid of the account `linuxhello-ctap`; without it every `Ctap*` call is `Denied`.
    pub ctap_account: Option<u32>,
    /// Which users' keys the Agent holds; without it every `Ctap*` request is `Denied`.
    pub key_holders: Option<Arc<dyn KeyHolders>>,
    /// What answers an admitted CTAP2 request; [`ctap::NoProvider`] by default.
    pub ctap_backend: Option<Arc<dyn CtapBackend>>,
    /// The CTAP2 requests in flight, shared with the virtual key manager so that it ends a key's
    /// request before it removes the key (ADR-0033, decision 6); a fresh set by default.
    pub ctap_pending: Option<Pending>,
    /// What the prompt window's calls use; without it every such call is `Denied`.
    pub prompt_window: Option<PromptWindow>,
    /// What `ListFingerprints` and `DeleteFingerprint` use; without it they are `Unavailable`.
    pub fingerprints: Option<Fingerprints>,
    /// What the face calls use; without it they are `Unavailable`.
    pub faces: Option<Faces>,
    /// What `Reset` asks before a user resets their own enrolment.
    pub polkit: Option<Polkit>,
    /// The users' lists of passkeys, which `Reset` deletes from. Without it `Reset` deletes no
    /// passkey, which only a test leaves so.
    pub credential_index: Option<Arc<CredentialIndex>>,
    /// How long an authentication may take; a minute by default.
    pub auth_deadline: Option<Duration>,
    /// What tells where the caller of a `sudo` or `session` prompt is; without it no caller is
    /// asked about, which only a test does.
    pub session_probe: Option<Arc<dyn SessionProbe>>,
    /// What tells whether the PIN was typed since the machine started, and opens the unlock window after a
    /// match; without it every match counts and opens nothing, which only a test does.
    pub openings: Option<Openings>,
    /// What checks the caller's PIN before `SetUserPolicy` stores a layer (ADR-0018, amendment
    /// of 2026-12-06); without it `SetUserPolicy` is `Unavailable`.
    pub pin_verifier: Option<Arc<dyn PinVerifier>>,
    /// The moments that close every open list of passkeys; without it only time and the caller close one.
    pub locks: Option<Arc<Locks>>,
}

/// The request layer `api` rebuilt by `build`, which takes it by value. Only a service that is
/// being put together calls this, before anything else holds `api`; should another holder exist,
/// `api` is returned as it is.
fn rebuilt(api: Arc<Mutex<Api>>, build: impl FnOnce(Api) -> Api) -> Arc<Mutex<Api>> {
    match Arc::try_unwrap(api) {
        Ok(api) => Arc::new(Mutex::new(build(
            api.into_inner().unwrap_or_else(PoisonError::into_inner),
        ))),
        Err(shared) => shared,
    }
}

/// Serves the Agent's state API with everything in `extras`, and the thread that applies the
/// orchestrator's reports to the state store and sends the signals.
pub async fn serve_with_extras(
    builder: connection::Builder<'_>,
    config: Config,
    user_policies: Option<UserPolicyStore>,
    extras: Extras,
) -> zbus::Result<Connection> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let mut service = AgentService::with_audit(
        config,
        user_policies,
        extras.audit.unwrap_or_else(Audit::none),
    )
    .with_pin_socket(extras.pin_socket)
    .with_pin_lock(extras.pin_lock);
    service.pin_change = extras.pin_change;
    service.fingerprints = extras.fingerprints;
    service.faces = extras.faces;
    service.polkit = extras.polkit;
    service.credential_index = extras.credential_index;
    service.session_probe = extras.session_probe;
    service.openings = extras.openings;
    service.pin_verifier = extras.pin_verifier;
    service.passkey_files = extras.passkey_files;
    service.ctap_account = extras.ctap_account;
    service.key_holders = extras.key_holders;
    service.prompt_window = extras.prompt_window;
    if let Some(pending) = extras.ctap_pending {
        service.ctap_pending = pending;
    }
    if let Some(backend) = extras.ctap_backend {
        service.ctap_backend = backend;
    }
    service.api = rebuilt(service.api, |api| {
        api.with_key_probe(extras.key_probe)
            .with_locks(extras.locks.unwrap_or_default())
    });
    if let Some(methods) = extras.methods {
        service.methods = methods;
    }
    if let Some(deadline) = extras.auth_deadline {
        service.auth_deadline = deadline;
    }
    service.updates = Some(sender);
    let callers = service.callers.clone();
    let connection = builder
        .name(AGENT_BUS_NAME)
        .serve_at(AGENT_OBJECT_PATH, service)
        .build()
        .await?;
    watch_departures(&connection, callers).await?;
    apply_updates(&connection, receiver)?;
    Ok(connection)
}

/// Whether the person confirmed `action` with the account password, asked by polkit about the connection `sender`; root
/// needs no polkit. Otherwise how the job ends: `cancelled` for a closed dialog or prompt, `failure` for a wrong
/// password and without polkit. While polkit asks, the administrator window gets no method for that person; that ends
/// with the answer, and at once when the caller closes the prompt or leaves (`the_wait_ends_when_the_caller_leaves`).
fn confirmed(
    polkit: Option<&Polkit>,
    question: &Password<'_>,
    sender: &str,
    action: &str,
) -> Result<(), Outcome> {
    let fail = |reason| Outcome {
        reason,
        ..Outcome::new(PromptResult::Failure)
    };
    if question.needs_polkit {
        let answer = polkit.map_or(Answer::Unavailable, |polkit| {
            let _waiting = question.waits.begin(question.subject);
            futures_lite::future::block_on(futures_lite::future::or(
                polkit.check(sender, action),
                stopped(question.stop),
            ))
        });
        match answer {
            Answer::Yes => {}
            Answer::Dismissed => return Err(Outcome::new(PromptResult::Cancelled)),
            Answer::No => return Err(fail(PromptReason::NotRecognised)),
            Answer::Unavailable => return Err(fail(PromptReason::None)),
        }
    }
    if question.stop.is_cancelled() {
        return Err(Outcome::new(PromptResult::Cancelled));
    }
    Ok(())
}

/// Whose account password polkit asks for, and until when.
struct Password<'a> {
    /// Whether it is asked for at all: for anyone but root.
    needs_polkit: bool,
    /// Whose.
    subject: u32,
    /// Where it is noted that the Agent waits for it.
    waits: &'a PasswordWaits,
    /// Set when nobody waits for the answer any more.
    stop: &'a Cancel,
}

impl<'a> From<&'a ResetStart> for Password<'a> {
    fn from(start: &'a ResetStart) -> Self {
        Self {
            needs_polkit: start.needs_polkit,
            subject: start.subject,
            waits: &start.waits,
            stop: &start.stop,
        }
    }
}

/// How often a job that waits for polkit looks whether its prompt was closed.
const STOP_CHECK: Duration = Duration::from_millis(100);

/// Ends once `stop` is set: the answer to a question that nobody waits for any more.
async fn stopped(stop: &Cancel) -> Answer {
    while !stop.is_cancelled() {
        async_io::Timer::after(STOP_CHECK).await;
    }
    Answer::Dismissed
}

/// Applies the orchestrator's reports to the state store, one at a time, and sends the signals
/// they cause. It runs on a thread of its own, because the orchestrator runs on threads and the
/// store is behind the bus object; it ends when the service is dropped and the channel closes.
fn apply_updates(
    connection: &Connection,
    receiver: std::sync::mpsc::Receiver<AgentUpdate>,
) -> zbus::Result<()> {
    let connection = connection.clone();
    std::thread::Builder::new()
        .name("linuxhello-agent-updates".to_string())
        .spawn(move || {
            futures_lite::future::block_on(async move {
                while let Ok(report) = receiver.recv() {
                    let Ok(service) = connection
                        .object_server()
                        .interface::<_, AgentService>(AGENT_OBJECT_PATH)
                        .await
                    else {
                        continue;
                    };
                    let notes = {
                        let service = service.get().await;
                        let mut api = service.api();
                        if matches!(report.update, Update::Result(_)) {
                            let now = service.started.elapsed();
                            api.change_ended(report.uid, &report.prompt, report.generation, now);
                        }
                        api.job_report(report.uid, &report.prompt, report.generation, report.update)
                    };
                    for note in &notes {
                        send(&connection, note).await;
                    }
                }
            });
        })
        .map_err(|e| zbus::Error::Failure(e.to_string()))?;
    Ok(())
}

/// How long a finger test waits for a touch before it gives the reader back.
const FINGER_TEST_LIMIT: Duration = Duration::from_secs(30);

/// One attempt of `method`, stopped by `stop` or after [`FINGER_TEST_LIMIT`], as the outcome of a prompt.
fn finger_test(method: &mut dyn Method, stop: &Cancel) -> Outcome {
    let limit = Cancel::default();
    let (ended, end) = std::sync::mpsc::channel::<()>();
    let (watched, limited) = (stop.clone(), limit.clone());
    std::thread::spawn(move || {
        let until = std::time::Instant::now() + FINGER_TEST_LIMIT;
        while !watched.is_cancelled() && std::time::Instant::now() < until {
            // Ends as soon as the attempt does, which drops the sender.
            if end.recv_timeout(Duration::from_millis(50))
                == Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
            {
                return;
            }
        }
        limited.cancel();
    });
    let how = if method.available() {
        method.run(&limit)
    } else {
        MethodEnd::Unavailable
    };
    drop(ended);
    let failed = |reason| Outcome {
        reason,
        ..Outcome::new(PromptResult::Failure)
    };
    match how {
        MethodEnd::Success => Outcome::new(PromptResult::Success),
        MethodEnd::Failure(reason) => failed(reason),
        MethodEnd::Cancelled if stop.is_cancelled() => Outcome::new(PromptResult::Cancelled),
        MethodEnd::Cancelled => failed(linuxhello_dbus::PromptReason::Timeout),
        MethodEnd::Unavailable | MethodEnd::LockedOut(_) => {
            failed(linuxhello_dbus::PromptReason::None)
        }
    }
}

/// Whether the Agent's bus loop answers: a `GetCapabilities` call to its own name goes through the
/// bus daemon and back into the object server and the Agent's interface, and must be answered
/// within `within`. The watchdog pings the service manager only after this returns true, so a hung
/// loop, a handler that holds the interface, or one that holds the Agent's state, is a missed ping
/// (`a_bus_loop_that_answers_is_alive_and_an_absent_one_is_not`,
/// `a_bus_loop_whose_interface_is_held_is_not_alive`, R-20, #362). `Peer.Ping` would not do:
/// zbus answers it without the interface.
pub async fn bus_alive(connection: &Connection, within: std::time::Duration) -> bool {
    let ping = async {
        connection
            .call_method(
                Some(AGENT_BUS_NAME),
                AGENT_OBJECT_PATH,
                Some(AGENT_INTERFACE),
                "GetCapabilities",
                &(),
            )
            .await
            .is_ok()
    };
    let timeout = async {
        async_io::Timer::after(within).await;
        false
    };
    futures_lite::future::or(ping, timeout).await
}

/// Asks the bus for `NameOwnerChanged` and, for every unique name that loses its owner, removes
/// the prompts that connection opened and its subscriptions
/// (`a_prompt_is_removed_when_its_opener_leaves_the_bus`). The leaving connection is the first
/// argument of the signal; the sender of the signal is the bus itself. The connection's entry in
/// `callers` goes first, without waiting for the interface
/// (`cached_credentials_are_dropped_when_the_peer_leaves`).
async fn watch_departures(connection: &Connection, callers: CallerCache) -> zbus::Result<()> {
    let bus = fdo::DBusProxy::new(connection).await?;
    let mut changes = bus.receive_name_owner_changed().await?;
    let connection = connection.clone();
    // The bus connection drives its own I/O; this thread only waits for the signal. It ends
    // when the signal stream ends, that is when the connection is closed.
    std::thread::Builder::new()
        .name("linuxhello-agent-watch-departures".to_string())
        .spawn(move || {
            futures_lite::future::block_on(async move {
                while let Some(change) = changes.next().await {
                    let Ok(args) = change.args() else { continue };
                    let name = args.name().as_str();
                    if name.starts_with(':') && args.new_owner().is_none() {
                        callers.evict(name);
                        if let Ok(service) = connection
                            .object_server()
                            .interface::<_, AgentService>(AGENT_OBJECT_PATH)
                            .await
                        {
                            let notes = {
                                let service = service.get().await;
                                let mut api = service.api();
                                api.peer_left(name);
                                api.take_closures()
                            };
                            for note in &notes {
                                send(&connection, note).await;
                            }
                        }
                    }
                }
            });
        })
        .map_err(|e| zbus::Error::Failure(e.to_string()))?;
    Ok(())
}

/// How many [`off_thread`] calls may run at once. A user who sends many status calls while the TPM
/// provider is slow gets "nobody can tell" for the rest, not a thread each.
const MAX_PROBES: usize = 4;

/// How many CTAP2 requests run at once: one per key, counted apart from [`PROBES`] so that a
/// request that waits for the user does not hold up a status call.
static CTAP_REQUESTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many [`off_thread`] calls are running.
static PROBES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The pause of every PIN as `probe` knows it, which may wait for the TPM provider; [`Pause::Off`] when nobody can say.
fn pause_now(probe: Option<&Arc<dyn KeyProbe>>) -> Pause {
    probe
        .and_then(|probe| probe.tpm_limits())
        .map_or(Pause::Off, |limits| pause_of(&limits))
}

/// Runs `work` on a thread of its own and waits for it without blocking the bus thread: the thread
/// closes its end of a socket pair when done, which wakes this one. `None` when [`MAX_PROBES`] are
/// running, when no thread or socket can be had, or when `work` panicked.
async fn off_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    off_thread_counted(&PROBES, work).await
}

/// [`off_thread`], counting the running calls in `running`.
async fn off_thread_counted<T: Send + 'static>(
    running: &'static std::sync::atomic::AtomicUsize,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    /// Gives the place back when the wait ends, however it ends.
    struct Place(&'static AtomicUsize);
    impl Drop for Place {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }
    if running.fetch_add(1, Ordering::SeqCst) >= MAX_PROBES {
        running.fetch_sub(1, Ordering::SeqCst);
        return None;
    }
    let _place = Place(running);
    let (done, wake) = std::os::unix::net::UnixStream::pair().ok()?;
    let wake = async_io::Async::new(wake).ok()?;
    let slot = Arc::new(Mutex::new(None));
    let put = Arc::clone(&slot);
    std::thread::Builder::new()
        .name("linuxhello-probe".into())
        .spawn(move || {
            let value = work();
            *put.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
            // Dropping `done` here, or in a panic's unwinding, wakes the waiter.
            drop(done);
        })
        .ok()?;
    let _ = wake.readable().await;
    let value = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
    value
}

/// The caller as the bus describes it: the uid of the sender's connection, or none when there is
/// no sender or the bus does not answer, and the sender's unique bus name from the message header
/// (the bus daemon sets it; the caller cannot). The uid comes from `callers` once the bus has
/// given it for this connection.
async fn caller_of(
    connection: &Connection,
    sender: Option<&UniqueName<'_>>,
    callers: &CallerCache,
) -> Caller {
    caller_and_process(connection, sender, callers).await.0
}

/// The caller as [`caller_of`] finds it, and its process id as the bus reports it, or `None` when
/// the bus cannot give it. Both come from one `GetConnectionCredentials` call per connection.
async fn caller_and_process(
    connection: &Connection,
    sender: Option<&UniqueName<'_>>,
    callers: &CallerCache,
) -> (Caller, Option<u32>) {
    let Some(sender) = sender else {
        return (
            Caller {
                uid: None,
                peer: None,
            },
            None,
        );
    };
    let peer = PeerName::new(sender.as_str());
    let found = callers
        .resolve(sender.as_str(), || async {
            let bus = fdo::DBusProxy::new(connection).await.ok()?;
            let credentials = bus
                .get_connection_credentials(BusName::from(sender.clone()))
                .await
                .ok()?;
            Some(Credentials {
                uid: credentials.unix_user_id()?,
                pid: credentials.process_id(),
            })
        })
        .await;
    (
        Caller {
            uid: found.map(|c| c.uid),
            peer,
        },
        found.and_then(|c| c.pid),
    )
}

/// The errors of the Agent's interface, under `io.github.LinuxHello.Error` (ADR-0014, amendment
/// 2026-11-17; the closed set is `linuxhello_dbus::ERRORS`). A client matches the name. The text
/// is fixed for every error except `InvalidPolicy`, whose text is the parser's message about the
/// caller's own policy text.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "io.github.LinuxHello.Error")]
pub enum AgentError {
    /// An error of the bus connection itself, such as a failed reply.
    #[zbus(error)]
    ZBus(zbus::Error),
    /// The caller may not do this.
    Denied(String),
    /// A limit of the state store is reached.
    LimitReached(String),
    /// An argument is not valid.
    InvalidArgument(String),
    /// The caller's own policy text does not follow the schema.
    InvalidPolicy(String),
    /// A service the request needs is not available.
    Unavailable(String),
    /// What the Agent stored for the caller cannot be read.
    Damaged(String),
}

/// The D-Bus error for a refusal of the request layer.
fn to_bus(error: ApiError) -> AgentError {
    match error {
        ApiError::Denied => AgentError::Denied("not allowed".to_string()),
        ApiError::LimitReached => AgentError::LimitReached("limit reached".to_string()),
        ApiError::InvalidArgument => AgentError::InvalidArgument("invalid argument".to_string()),
        ApiError::InvalidPolicy(message) => AgentError::InvalidPolicy(message),
        ApiError::Unavailable => AgentError::Unavailable("unavailable".to_string()),
        ApiError::Damaged => AgentError::Damaged("the stored policy is damaged".to_string()),
    }
}

/// Sends one notification as a unicast signal to its peer. A peer that has gone away does not
/// undo the report, so a failure to send is ignored.
async fn send(connection: &Connection, note: &Notification) {
    let peer = Some(note.peer.0.as_str());
    let prompt = note.prompt_id.as_str();
    let sent = if note.signal == "Closed" {
        connection
            .emit_signal(
                peer,
                AGENT_OBJECT_PATH,
                AGENT_INTERFACE,
                note.signal,
                &(prompt,),
            )
            .await
    } else if note.signal == "MethodsAvailable" || note.signal == "ActiveMethods" {
        connection
            .emit_signal(
                peer,
                AGENT_OBJECT_PATH,
                AGENT_INTERFACE,
                note.signal,
                &(prompt, &note.values),
            )
            .await
    } else if note.signal == "MethodEnded" {
        let value = |at: usize| note.values.get(at).map_or("", String::as_str);
        let seconds: u32 = value(3).parse().unwrap_or(0);
        connection
            .emit_signal(
                peer,
                AGENT_OBJECT_PATH,
                AGENT_INTERFACE,
                note.signal,
                &(prompt, value(0), value(1), value(2), seconds),
            )
            .await
    } else if note.signal == "EnrolProgress" {
        let value = |at: usize| note.values.get(at).map_or("", String::as_str);
        let number = |at: usize| value(at).parse::<u32>().unwrap_or(0);
        connection
            .emit_signal(
                peer,
                AGENT_OBJECT_PATH,
                AGENT_INTERFACE,
                note.signal,
                &(prompt, value(0), number(1), number(2)),
            )
            .await
    } else if note.signal == "Result" {
        let value = |at: usize| note.values.get(at).map_or("", String::as_str);
        let seconds: u32 = value(2).parse().unwrap_or(0);
        connection
            .emit_signal(
                peer,
                AGENT_OBJECT_PATH,
                AGENT_INTERFACE,
                note.signal,
                &(prompt, value(0), value(1), seconds),
            )
            .await
    } else {
        let value = note.values.first().map_or("", String::as_str);
        connection
            .emit_signal(
                peer,
                AGENT_OBJECT_PATH,
                AGENT_INTERFACE,
                note.signal,
                &(prompt, value),
            )
            .await
    };
    drop(sent);
}

#[interface(name = "io.github.LinuxHello.Agent1")]
impl AgentService {
    /// Opens a prompt owned by the caller. `subject_uid` is the uid being authenticated, or -1
    /// when it is not known yet.
    async fn open_prompt(
        &self,
        prompt_id: &str,
        subject_uid: i64,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let subject = match subject_uid {
            -1 => None,
            uid => Some(u32::try_from(uid).map_err(|_| to_bus(ApiError::InvalidArgument))?),
        };
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let opener = header
            .sender()
            .ok_or_else(|| to_bus(ApiError::Denied))?
            .as_str()
            .to_string();
        let result = self
            .api()
            .open_prompt_from(caller, &opener, prompt_id, subject);
        self.flush(connection).await;
        result.map_err(to_bus)
    }

    /// Changes one part of a prompt's state and signals the subscribed peers. `signal` is one
    /// of `MethodsAvailable`, `ActiveMethods`, `State` and `Result`.
    async fn report_state(
        &self,
        prompt_id: &str,
        signal: &str,
        values: Vec<String>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let values: Vec<&str> = values.iter().map(String::as_str).collect();
        let result = self.api().report_state(caller, prompt_id, signal, &values);
        self.flush(connection).await;
        for note in &result.map_err(to_bus)? {
            send(connection, note).await;
        }
        Ok(())
    }

    /// The state of a prompt: the methods available, the active method, the state and the
    /// result. The active method and the result are empty strings when there is none.
    async fn get_state(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(Vec<String>, Vec<String>, String, String, String, u32), AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let reply = self.api().get_state(caller, prompt_id).map_err(to_bus)?;
        Ok((
            reply.methods,
            reply.active,
            reply.state,
            reply.result.unwrap_or_default(),
            reply.reason,
            reply.retry_after,
        ))
    }

    /// The options the key of `uid` offers now, for a browser's `authenticatorGetInfo`
    /// (ADR-0033). Only the helper's account may ask, and only for a key the Agent holds.
    async fn ctap_get_info(
        &self,
        uid: u32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<Fields, AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        self.admit_ctap(&caller, uid)?;
        Ok(self.ctap_backend.get_info(uid))
    }

    /// Creates a passkey for a browser's `authenticatorMakeCredential` (ADR-0033): the CTAP2
    /// status byte and the answer's fields.
    async fn ctap_make_credential(
        &self,
        uid: u32,
        request: u32,
        params: Fields,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<ctap::Answer, AgentError> {
        let sender = header.sender().map(|name| name.to_owned());
        self.ctap_request(
            Command::MakeCredential,
            uid,
            request,
            params,
            sender,
            connection,
        )
        .await
    }

    /// Signs in with a passkey for a browser's `authenticatorGetAssertion` (ADR-0033): the CTAP2
    /// status byte and the answer's fields.
    async fn ctap_get_assertion(
        &self,
        uid: u32,
        request: u32,
        params: Fields,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<ctap::Answer, AgentError> {
        let sender = header.sender().map(|name| name.to_owned());
        self.ctap_request(
            Command::GetAssertion,
            uid,
            request,
            params,
            sender,
            connection,
        )
        .await
    }

    /// Ends the pending request `request` of the key of `uid`: the browser cancelled it, and the
    /// pending call answers `0x2D` (ADR-0033, decision 6). Only the helper's account may cancel; a
    /// request that is not pending changes nothing.
    async fn ctap_cancel(
        &self,
        uid: u32,
        request: u32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        if caller.uid.is_none() || caller.uid != self.ctap_account {
            return Err(to_bus(ApiError::Denied));
        }
        self.ctap_pending.cancel(uid, request);
        Ok(())
    }

    /// Returns the version of the interface and the names of the optional members this Agent
    /// supports, so that a client can tell what it may use. Any user may ask; the answer is the
    /// same for everyone and says nothing about a prompt, a user or a file.
    ///
    /// The watchdog calls it to learn that the Agent answers ([`bus_alive`]), so it takes the
    /// state's lock for a moment: an Agent stuck while holding its state misses the ping.
    async fn get_capabilities(&self) -> (u32, Vec<String>) {
        drop(self.api());
        (
            INTERFACE_VERSION,
            CAPABILITIES
                .iter()
                .map(|name| (*name).to_string())
                .collect(),
        )
    }

    /// Registers the calling connection to be told by `PromptStarted` when a prompt it may read
    /// starts: its own user's, and for a prompt host root's login prompts (ADR-0014, amendment of
    /// 2026-11-22).
    async fn watch_prompts(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let sender = header
            .sender()
            .ok_or_else(|| to_bus(ApiError::Denied))?
            .as_str()
            .to_string();
        self.api().watch_prompts(caller, &sender).map_err(to_bus)
    }

    /// Subscribes the calling connection to the prompt's signals.
    async fn subscribe(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let sender = header
            .sender()
            .ok_or_else(|| to_bus(ApiError::Denied))?
            .as_str()
            .to_string();
        let result = self.api().subscribe(caller, &sender, prompt_id);
        self.flush(connection).await;
        result.map_err(to_bus)
    }

    /// Stops the signals of the prompt to the calling connection.
    async fn unsubscribe(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let sender = header
            .sender()
            .ok_or_else(|| to_bus(ApiError::Denied))?
            .as_str()
            .to_string();
        let result = self.api().unsubscribe(caller, &sender, prompt_id);
        self.flush(connection).await;
        result.map_err(to_bus)
    }

    /// Closes a prompt opened by the caller.
    async fn close_prompt(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let result = self.api().close_prompt(caller, prompt_id);
        self.flush(connection).await;
        result.map_err(to_bus)
    }

    /// Returns the caller's user policy as TOML text.
    async fn get_user_policy(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<String, AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        self.api().get_user_policy(caller).map_err(to_bus)
    }

    /// Starts the authentication of a prompt for a context: the Agent runs the methods the
    /// context allows, or for the lock screen a part of them (`unlock:pin`, `unlock:sensors`), and reports by the
    /// signals and `GetState`. `admin-window` is polkit's administrator window: the rules of `sudo`, no method at all
    /// unless the person is at this machine, and `Unavailable` while the Agent itself waits for that person's account
    /// password (ADR-0027, amendment of 2026-12-29, second part; #799). Returns at once.
    async fn authenticate(
        &self,
        prompt_id: &str,
        context: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        // The process id is the bus daemon's word about the caller, not the caller's own: it is what
        // logind is asked about when the context needs a seat.
        let (caller, process) =
            caller_and_process(connection, header.sender(), &self.callers).await;
        let start = self
            .api()
            .begin_authentication(caller, prompt_id, context)
            .map_err(to_bus)?;
        // From here on the policy context alone; the part only chooses among the methods.
        let context = start.context.as_str();
        let notes = self
            .api()
            .started_notes(start.opener_uid, &start.prompt, context);
        for note in &notes {
            send(connection, note).await;
        }
        let Some(updates) = self.updates.clone() else {
            self.api().agent_report(
                start.opener_uid,
                &start.prompt,
                Update::Result(Outcome::new(PromptResult::Failure)),
            );
            return Err(to_bus(ApiError::Unavailable));
        };
        // The PIN method waits for the PIN announced for this prompt and for no other (P-46).
        let target = PinTarget {
            opener: start.opener_uid,
            prompt: start.prompt.clone(),
        };
        let methods = methods_of_part(
            start.part,
            start.rule.factors,
            (self.methods)(start.subject, &target, context),
        );
        let deadline = match start.part {
            // The lock screen's service for a reader waits two minutes for a touch, and then the reader is
            // free again (ADR-0023, amendment of 2026-12-28, point 3).
            SignInPart::Sensors => self.auth_deadline * 2,
            SignInPart::Whole | SignInPart::Pin => self.auth_deadline,
        };
        let (prompt, opener) = (start.prompt.clone(), start.opener_uid);
        // Asked on the job's thread, never here: logind may be slow.
        let seat_check = needs_local_seat(context)
            .then(|| self.session_probe.clone())
            .flatten()
            .map(|probe| (probe, self.api().audit_handle()));
        // The lock screen's own rule. Its PIN part starts no sensor, so there is nothing to ask for it.
        let lock_screen_check = (context == "unlock" && start.part != SignInPart::Pin)
            .then(|| self.session_probe.clone())
            .flatten()
            .map(|probe| (probe, self.api().audit_handle()));
        let watch = needs_local_seat(context)
            .then(|| self.api().locks_handle())
            .map(|locks| locks.watch(start.subject, start.stop.clone()));
        let (openings, opens_the_window) = (self.openings.clone(), opens_window(context));
        self.spawn_job(&prompt, opener, move || {
            let mut methods = methods;
            // Root speaks for the program that it named, and nobody else can name one.
            let asker = if start.admin_window && start.opener_uid == 0 {
                start.shown_by
            } else {
                process
            };
            let where_is = |probe: &dyn SessionProbe| {
                if start.admin_window {
                    probe.of_admin_window(asker, start.subject)
                } else {
                    asker.map_or(Locality::Unknown, |pid| probe.locality(pid, start.subject))
                }
            };
            if let Some((probe, audit)) = &seat_check {
                if let Some(why) = where_is(&**probe).refusal() {
                    audit.record(Event::sensors_refused(start.subject, why));
                    // The PIN is never refused for this reason: it is what the TPM checks, from anywhere. Only the
                    // administrator window is for somebody at this machine, and has the password for everybody else.
                    methods
                        .retain(|method| !start.admin_window && method.kind() == AuthMethod::Pin);
                }
            }
            if let Some((probe, audit)) = &lock_screen_check {
                let place = asker.map_or(Locality::Unknown, |pid| {
                    probe.lock_screen(pid, start.subject)
                });
                if let Some(why) = place.refusal() {
                    audit.record(Event::sensors_refused(start.subject, why));
                    methods.retain(|method| method.kind() == AuthMethod::Pin);
                }
            }
            let mut reporter = ChannelReporter {
                updates: updates.clone(),
                uid: start.opener_uid,
                prompt: start.prompt.clone(),
                generation: start.generation,
            };
            // After a start of the machine a finger and a face count only once the PIN was typed.
            let (methods, typed) = match openings.clone() {
                Some(openings) => {
                    let subject = start.subject;
                    after_the_pin(methods, move || openings.pin_typed_since_start(subject))
                }
                None => (methods, None),
            };
            let ran = catch_unwind(AssertUnwindSafe(|| {
                let mut at_the_screen = AtTheScreen {
                    inner: &mut reporter,
                    was_locked: &|| watch.as_ref().is_some_and(LockWatch::was_locked),
                    is_there: &|| {
                        seat_check
                            .as_ref()
                            .is_none_or(|(probe, _)| where_is(&**probe).refusal().is_none())
                    },
                    also_the_pin: start.admin_window,
                    matched: false,
                };
                Orchestrator::run(
                    &start.rule,
                    methods,
                    &mut at_the_screen,
                    deadline,
                    &start.stop,
                )
            }));
            match ran {
                // A finger or a face stood in for the PIN, so it opens the window too.
                Ok(outcome) if outcome.result == PromptResult::Success => {
                    if let Some(openings) = openings.filter(|_| opens_the_window) {
                        if typed.is_some_and(|typed| typed.matched()) {
                            openings.after_match(start.subject);
                        } else {
                            openings.pin_typed();
                        }
                    }
                }
                Ok(_) => {}
                // Whatever went wrong, the prompt must not stay "running" for ever.
                Err(_) => reporter.report(Update::Result(Outcome::new(PromptResult::Failure))),
            }
        })
    }

    /// Starts setting the caller's first PIN: the Agent waits for one PIN on the PIN socket and
    /// reports the outcome as the prompt's `Result`. Returns at once (ADR-0021, amendment
    /// 2026-11-20).
    async fn set_pin(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.start_pin_job(prompt_id, false, &header, connection)
            .await
    }

    /// Starts changing the caller's PIN: the Agent waits for the current PIN and then the new one
    /// on the PIN socket and reports the outcome as the prompt's `Result`. Returns at once.
    async fn change_pin(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.start_pin_job(prompt_id, true, &header, connection)
            .await
    }

    /// Starts setting up the caller's passkey file, the KeePassXC file that holds the portable
    /// passkeys, on a prompt the caller opened for itself (ADR-0021, amendment of 2026-12-23; #675).
    /// The Agent waits for the current PIN and then for the file's password on the PIN socket, each
    /// announced with its own `ExpectPin`. It makes the checks `ChangePin` makes and returns at once;
    /// the end is the prompt's `Result`: `success` once the file is there, the password opens it and
    /// the TPM keeps the password. Neither secret is in a message of the bus
    /// (`the_file_password_is_never_a_dbus_message_body`).
    async fn set_passkey_file(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (Some(pin_change), Some(lock), Some(updates), Some(verifier), Some(files)) = (
            self.pin_change.clone(),
            self.lock.clone(),
            self.updates.clone(),
            self.pin_verifier.clone(),
            self.passkey_files.clone(),
        ) else {
            return Err(to_bus(ApiError::Unavailable));
        };
        let has_pin = caller
            .uid
            .is_some_and(|uid| pin_change.enrolment.has_pin(uid));
        // The same checks as `ChangePin`: the caller's own prompt, a PIN set, one job at a time.
        let start = {
            let mut api = self.api();
            let start = api
                .begin_pin_change(caller, prompt_id, true, has_pin)
                .map_err(to_bus)?;
            api.set_job_action(start.opener_uid, &start.prompt, Action::PasskeyFile);
            start
        };
        // Registered before the call returns, so that a PIN sent right after it is not lost. It
        // waits for what is announced for this prompt and for no other (P-46).
        let Some(wait) = pin_change.inbox.wait_for_prompt(PinTarget {
            opener: start.opener_uid,
            prompt: start.prompt.clone(),
        }) else {
            return Err(self.end_unwaited(&start.prompt, start.opener_uid));
        };
        let (prompt, opener) = (start.prompt.clone(), start.opener_uid);
        self.spawn_job(&prompt, opener, move || {
            let job = CheckJob {
                subject: start.subject,
                wait: PIN_WAIT,
                lock: &lock,
                verifier: &*verifier,
                clock: wall_clock_seconds,
            };
            let ran = catch_unwind(AssertUnwindSafe(|| {
                run_set_passkey_file(&job, &*files, &*pin_change.enrolment, &wait, &start.stop)
            }));
            // Before the end is told: whoever hears it may start the next change at once.
            drop(wait);
            // Whatever went wrong, the prompt must not stay "running" for ever.
            let outcome = ran.unwrap_or_else(|_| Outcome::new(PromptResult::Failure));
            let _ = updates.send(AgentUpdate {
                uid: start.opener_uid,
                prompt: start.prompt,
                generation: start.generation,
                update: Update::Result(outcome),
            });
        })
    }

    /// Announces that the caller, who opened the prompt, is about to send one PIN on the PIN
    /// socket. The call carries the prompt id and nothing secret.
    async fn expect_pin(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        let (caller, process) =
            caller_and_process(connection, header.sender(), &self.callers).await;
        self.api()
            .expect_pin(caller, process, prompt_id, self.pin_socket.as_deref())
            .map_err(to_bus)
    }

    /// Asks for the PIN in the prompt window instead of on the caller's page: for a prompt that the caller
    /// opened for itself, and on which a change waits for the PIN. Returns at once; the change goes on with the
    /// right PIN, and how it ends is the prompt's `Result` as always. While another question of this person
    /// waits it is `LimitReached` (ADR-0034, amendment of 2026-12-29).
    async fn ask_for_pin(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let api = self.api();
        let asked = match &self.prompt_window {
            Some(window) => api
                .pin_question(&caller, prompt_id)
                .and_then(|(uid, target, reason)| window.desk.ask_page(uid, &target, reason)),
            None => Err(ApiError::Unavailable),
        };
        api.audited(&caller, asked).map_err(to_bus)
    }

    /// Returns the caller's enrolled fingers, by `fprintd`'s names, in the order of the closed set
    /// of ten; only ever the caller's own (ADR-0027, point 2).
    async fn list_fingerprints(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<Vec<String>, AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (fingerprints, username) = self.fingerprints_of(&caller)?;
        fingerprints
            .fprintd
            .list(&username)
            .await
            .map_err(|_| to_bus(ApiError::Unavailable))
    }

    /// Starts enrolling one of the caller's fingers on a prompt the caller opened for itself: the
    /// Agent first waits for the caller's PIN on the PIN socket and checks it, counted like any
    /// other, and only then starts `fprintd`'s enrolment. Each step is an `EnrolProgress` signal
    /// and the end is `Result`. Returns at once. Without a PIN set it is `InvalidArgument`
    /// (ADR-0027, points 2 and 4).
    async fn enrol_fingerprint(
        &self,
        prompt_id: &str,
        finger: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        if !FINGERS.contains(&finger) {
            return Err(to_bus(ApiError::InvalidArgument));
        }
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (fingerprints, username) = self.fingerprints_of(&caller)?;
        let (finger, verifier) = (finger.to_string(), Arc::clone(&fingerprints.verifier));
        let work = move |start: &PinStart, updates: &Sender<AgentUpdate>| {
            let mut progress = |step, done| {
                let _ = updates.send(AgentUpdate {
                    uid: start.opener_uid,
                    prompt: start.prompt.clone(),
                    generation: start.generation,
                    update: Update::Progress(step, done, 0),
                });
            };
            futures_lite::future::block_on(fingerprints.fprintd.enrol(
                &username,
                &finger,
                &start.stop,
                &mut progress,
            ))
        };
        self.start_change(caller, prompt_id, Action::Enrolment, verifier, work)
    }

    /// Starts the destructive reset after a forgotten PIN (ADR-0003, ADR-0027 point 5) on a prompt
    /// the caller opened: polkit asks the person for the account password (action
    /// `io.github.LinuxHello.reset`), root needs no polkit. Then the user's list of passkeys, and
    /// the PIN record with the wrapped root key in it, are deleted and the count of wrong PINs is cleared; the policy layer, the
    /// fingers and the face stay. Returns at once; the end is the `Result` signal.
    async fn reset(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (Some(pin_change), Some(lock), Some(updates)) = (
            self.pin_change.clone(),
            self.lock.clone(),
            self.updates.clone(),
        ) else {
            return Err(to_bus(ApiError::Unavailable));
        };
        let sender = header
            .sender()
            .ok_or_else(|| to_bus(ApiError::Denied))?
            .as_str()
            .to_string();
        let start = self.api().begin_reset(caller, prompt_id).map_err(to_bus)?;
        let polkit = self.polkit.clone();
        let index = self.credential_index.clone();
        std::thread::spawn(move || {
            let ran = catch_unwind(AssertUnwindSafe(|| {
                if let Err(outcome) =
                    confirmed(polkit.as_ref(), &(&start).into(), &sender, RESET_ACTION)
                {
                    return outcome;
                }
                // The passkeys first (ADR-0027, point 5, step 1): the index holds the only copy
                // of their wrapped keys. The PIN is kept when that fails, so that a second reset
                // starts from the same place.
                if index.is_some_and(|index| index.delete(start.subject).is_err()) {
                    return Outcome::new(PromptResult::Failure);
                }
                if pin_change.enrolment.forget(start.subject).is_err() {
                    return Outcome::new(PromptResult::Failure);
                }
                match lock.record_pin_success(start.subject) {
                    Ok(()) => Outcome::new(PromptResult::Success),
                    Err(_) => Outcome::new(PromptResult::Failure),
                }
            }));
            let outcome = ran.unwrap_or_else(|_| Outcome::new(PromptResult::Failure));
            let _ = updates.send(AgentUpdate {
                uid: start.opener_uid,
                prompt: start.prompt,
                generation: start.generation,
                update: Update::Result(outcome),
            });
        });
        Ok(())
    }

    /// Starts ending the caller's PIN lock before its time (ADR-0027, amendment of 2026-12-27, second part; #792) on a
    /// prompt the caller opened: polkit asks the person for the account password (action
    /// `io.github.LinuxHello.end-pin-lock`), root needs no polkit. It is as if the time had run out, once until the
    /// next right PIN. While every PIN on the computer is paused (P-36) it ends the pause too, for this person alone
    /// and once until the TPM's count is below half again; three wrong PINs may follow (amendment of 2026-12-28, second
    /// part; #843, `the_account_password_ends_a_paused_pin`). Returns at once; the end is the `Result` signal.
    /// `InvalidArgument` when the PIN is neither locked nor paused and `LimitReached` when nothing is left that the
    /// password could end; then nobody is asked for one.
    async fn end_pin_lock(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (Some(lock), Some(updates)) = (self.lock.clone(), self.updates.clone()) else {
            return Err(to_bus(ApiError::Unavailable));
        };
        let sender = header
            .sender()
            .ok_or_else(|| to_bus(ApiError::Denied))?
            .as_str()
            .to_string();
        // Asked before the state lock is taken, like the status (R-20, #362).
        let probe = self.api().key_probe();
        let asked = probe.clone();
        let pause = off_thread(move || pause_now(asked.as_ref()))
            .await
            .unwrap_or(Pause::Off);
        let start = self
            .api()
            .begin_end_pin_lock(caller, prompt_id, pause)
            .map_err(to_bus)?;
        let polkit = self.polkit.clone();
        std::thread::spawn(move || {
            let ran = catch_unwind(AssertUnwindSafe(|| {
                if let Err(outcome) = confirmed(
                    polkit.as_ref(),
                    &(&start).into(),
                    &sender,
                    END_PIN_LOCK_ACTION,
                ) {
                    return outcome;
                }
                // Asked again: another prompt may have used it up while this one waited for the password.
                let now = wall_clock_seconds();
                Outcome::new(
                    match lock.end_early(
                        start.subject,
                        now,
                        pause_now(probe.as_ref()),
                        start.needs_polkit,
                    ) {
                        Ok(EarlyEnd::Possible | EarlyEnd::NotLocked) => PromptResult::Success,
                        Ok(EarlyEnd::UsedUp) | Err(_) => PromptResult::Failure,
                    },
                )
            }));
            let outcome = ran.unwrap_or_else(|_| Outcome::new(PromptResult::Failure));
            let _ = updates.send(AgentUpdate {
                uid: start.opener_uid,
                prompt: start.prompt,
                generation: start.generation,
                update: Update::Result(outcome),
            });
        });
        Ok(())
    }

    /// Starts deleting one of the caller's fingers on a prompt the caller opened for itself: the Agent first
    /// waits for the caller's PIN on the PIN socket and checks it, counted like any other, so that nobody at an
    /// unlocked computer removes the owner's fingers through the Agent (ADR-0027, amendment of 2026-12-27; #787,
    /// `deleting_a_finger_asks_for_the_pin_first`). A finger that is not enrolled changes nothing. Returns at once;
    /// the end is `Result`. Without a PIN set it is `InvalidArgument`.
    async fn delete_fingerprint(
        &self,
        prompt_id: &str,
        finger: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        if !FINGERS.contains(&finger) {
            return Err(to_bus(ApiError::InvalidArgument));
        }
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (fingerprints, username) = self.fingerprints_of(&caller)?;
        let finger = finger.to_string();
        self.start_after_pin(caller, prompt_id, Action::FingerDeletion, move |start| {
            // Who closed the page after typing the PIN has changed their mind.
            !start.stop.is_cancelled()
                && futures_lite::future::block_on(fingerprints.fprintd.delete(&username, &finger))
                    .is_ok()
        })
    }

    /// Returns whether the caller has at least one face model; only ever the caller's own
    /// (ADR-0027, point 3). `Unavailable` without the face helper or without Howdy.
    async fn has_face(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<bool, AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (faces, username) = self.faces_of(&caller)?;
        faces
            .helper
            .has(&username)
            .await
            .map_err(|_| to_bus(ApiError::Unavailable))
    }

    /// Starts deleting every face model of the caller on a prompt the caller opened for itself, after the caller's
    /// PIN as for [`Self::delete_fingerprint`] (`deleting_the_face_asks_for_the_pin_first`,
    /// `a_caller_deletes_only_its_own_face`). A caller without a model changes nothing. Returns at once; the end is
    /// `Result`.
    async fn delete_face(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (faces, username) = self.faces_of(&caller)?;
        self.start_after_pin(caller, prompt_id, Action::FaceDeletion, move |start| {
            !start.stop.is_cancelled()
                && futures_lite::future::block_on(faces.helper.clear(&username)).is_ok()
        })
    }

    /// Starts one recognition attempt for the caller's own face on a prompt the caller opened for
    /// itself; the end is `Result` (`success`, or `failure` with `not-recognised`, `too-dark` or
    /// `not-infrared`).
    /// It needs no PIN because it signs nobody in (ADR-0027, point 3,
    /// `a_face_test_signs_nobody_in`). Returns at once.
    async fn test_face(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (faces, username) = self.faces_of(&caller)?;
        let updates = self
            .updates
            .clone()
            .ok_or_else(|| to_bus(ApiError::Unavailable))?;
        let start = self
            .api()
            .begin_face_test(caller, prompt_id)
            .map_err(to_bus)?;
        std::thread::spawn(move || {
            let ran = catch_unwind(AssertUnwindSafe(|| {
                let infrared = (faces.infrared_required)(start.opener_uid);
                faces.helper.test(&username, infrared, &start.stop)
            }));
            let outcome = ran.unwrap_or_else(|_| Outcome::new(PromptResult::Failure));
            let _ = updates.send(AgentUpdate {
                uid: start.opener_uid,
                prompt: start.prompt,
                generation: start.generation,
                update: Update::Result(outcome),
            });
        });
        Ok(())
    }

    /// Starts one attempt to recognise a finger of the caller on a prompt the caller opened for itself; the
    /// end is `Result` (`success`, or `failure` with `not-recognised`, or with no reason when the reader
    /// cannot be used). It needs no PIN because it signs nobody in (`a_finger_test_signs_nobody_in`), and it
    /// gives the reader back after [`FINGER_TEST_LIMIT`]. fprintd does not say which finger it was. Returns
    /// at once.
    async fn test_fingerprint(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (fingerprints, username) = self.fingerprints_of(&caller)?;
        let updates = self
            .updates
            .clone()
            .ok_or_else(|| to_bus(ApiError::Unavailable))?;
        let start = self
            .api()
            .begin_test(caller, prompt_id, Action::FingerTest)
            .map_err(to_bus)?;
        let (prompt, opener) = (start.prompt.clone(), start.opener_uid);
        self.spawn_job(&prompt, opener, move || {
            let ran = catch_unwind(AssertUnwindSafe(|| {
                finger_test(&mut fingerprints.fprintd.method(&username), &start.stop)
            }));
            let _ = updates.send(AgentUpdate {
                uid: start.opener_uid,
                prompt: start.prompt,
                generation: start.generation,
                update: Update::Result(ran.unwrap_or_else(|_| Outcome::new(PromptResult::Failure))),
            });
        })
    }

    /// Starts recording a face model for the caller on a prompt the caller opened for itself: the
    /// Agent first waits for the caller's PIN on the PIN socket and checks it, counted like any
    /// other, and only then asks the face helper to record (`face_enrolment_asks_for_the_pin_first`).
    /// The step `waiting` (look at the camera) is an `EnrolProgress` signal and the end is
    /// `Result`: `success`, or `failure` with `no-face`, `too-dark` or `not-infrared`. A new model is added next to
    /// those that exist. Returns at once. Without a PIN set it is `InvalidArgument` (ADR-0027,
    /// points 3 and 4).
    async fn enrol_face(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (faces, username) = self.faces_of(&caller)?;
        let verifier = Arc::clone(&faces.verifier);
        let work = move |start: &PinStart, updates: &Sender<AgentUpdate>| {
            let _ = updates.send(AgentUpdate {
                uid: start.opener_uid,
                prompt: start.prompt.clone(),
                generation: start.generation,
                update: Update::Progress(linuxhello_dbus::EnrolStep::Waiting, 0, 0),
            });
            faces.helper.enrol(
                &username,
                (faces.infrared_required)(start.opener_uid),
                &start.stop,
            )
        };
        self.start_change(caller, prompt_id, Action::FaceEnrolment, verifier, work)
    }

    /// Asks for the caller's PIN and then opens a round on this prompt: until it closes, `EnrolFingerprint`,
    /// `DeleteFingerprint`, `EnrolFace` and `DeleteFace` on this prompt ask for no PIN (ADR-0027, amendment
    /// of 2026-12-28). Returns at once; the end is the prompt's `Result`.
    async fn open_enrolment(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let api = Arc::clone(&self.api);
        self.start_after_pin(caller, prompt_id, Action::EnrolmentRound, move |start| {
            api.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .open_round(start.opener_uid, &start.prompt, start.generation)
        })
    }

    /// Returns whether the caller has a PIN, and when it was set or last changed in seconds since
    /// the Unix epoch (`0` without one); only ever the caller's own (ADR-0027, point 1).
    async fn get_pin_state(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(bool, u64), AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        self.api().get_pin_state(caller).map_err(to_bus)
    }

    /// The caller's notification told them that somebody typed wrong PINs for their account; from now on that is no
    /// news any more (ADR-0024, amendment of 2026-12-29).
    async fn wrong_pins_told(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        self.api().wrong_pins_told(&caller).map_err(to_bus)
    }

    /// The caller has seen on the settings page that somebody typed wrong PINs for their account; the Agent forgets
    /// it. The PIN lock keeps its count.
    async fn wrong_pins_seen(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        self.api().wrong_pins_seen(&caller).map_err(to_bus)
    }

    /// Returns the websites for which the caller has a passkey in the TPM that the Agent keeps a
    /// record of: names only, and only ever the caller's own (ADR-0027, amendment of 2026-12-22).
    async fn list_passkey_websites(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<Vec<String>, AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        self.api()
            .list_passkey_websites(caller, self.credential_index.as_deref())
            .map_err(to_bus)
    }

    /// Asks for the caller's PIN and then opens the list of the caller's passkeys on this prompt, for
    /// `GetPasskeys` and `DeletePasskey` (ADR-0027, amendment of 2026-12-26). Returns at once; the end is
    /// the prompt's `Result`. A list that cannot be trusted is refused before the PIN is asked.
    async fn open_passkey_list(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let index = self.index()?;
        let uid = caller.uid.ok_or_else(|| to_bus(ApiError::Denied))?;
        index
            .tpm_records(uid)
            .map_err(|_| to_bus(ApiError::Damaged))?;
        let api = Arc::clone(&self.api);
        self.start_after_pin(caller, prompt_id, Action::PasskeyList, move |start| {
            let Ok(records) = index.tpm_records(start.subject) else {
                return false;
            };
            let handles = records.iter().map(|record| record.handle).collect();
            api.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .open_passkey_list(start.opener_uid, &start.prompt, start.generation, handles)
        })
    }

    /// Returns the passkeys of the list that `OpenPasskeyList` opened on this prompt: the number, the
    /// website, the account name, the display name and when it was made. The names are as the website gave
    /// them.
    async fn get_passkeys(
        &self,
        prompt_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<Vec<Listed>, AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (uid, numbered) = self.api().passkey_list(caller, prompt_id).map_err(to_bus)?;
        let records = self
            .index()?
            .tpm_records(uid)
            .map_err(|_| to_bus(ApiError::Damaged))?;
        // One that was deleted since is gone from the index and so from the answer; one that was made since
        // has no number here.
        Ok(numbered
            .into_iter()
            .filter_map(|(number, handle)| {
                let record = records.iter().find(|record| record.handle == handle)?;
                Some((
                    number,
                    record.rp_id.clone(),
                    record.user_name.clone().unwrap_or_default(),
                    record.user_display_name.clone().unwrap_or_default(),
                    record.created_at,
                ))
            })
            .collect())
    }

    /// Deletes the passkey with the number `passkey` of the list that is open on this prompt. The website
    /// is not told.
    async fn delete_passkey(
        &self,
        prompt_id: &str,
        passkey: u32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let (uid, numbered) = self.api().passkey_list(caller, prompt_id).map_err(to_bus)?;
        let (_, handle) = numbered
            .into_iter()
            .find(|(number, _)| *number == passkey)
            .ok_or_else(|| to_bus(ApiError::InvalidArgument))?;
        match self.index()?.remove(uid, &handle) {
            Ok(Some(removed)) => {
                let mut prefix = [0; 8];
                prefix.copy_from_slice(&removed.rp_id_hash[..8]);
                self.api()
                    .audit_handle()
                    .record(Event::passkey_deleted(uid, prefix));
                Ok(())
            }
            // It was deleted already.
            Ok(None) => Err(to_bus(ApiError::InvalidArgument)),
            Err(IndexError::Untrusted) => Err(to_bus(ApiError::Damaged)),
            Err(IndexError::Full | IndexError::Write) => Err(to_bus(ApiError::Unavailable)),
        }
    }

    /// Tells the prompt window which request it must show: the request's number and the website, as
    /// the request names it. Only the window the Agent started for the caller's waiting request
    /// gets an answer (ADR-0034, point 3). The window asks this first, whatever it was started for. When a
    /// question of a settings page waits for it instead, the answer is `Denied` as well, but it is no
    /// refusal of the caller and is not recorded
    /// (`the_windows_own_first_look_is_not_audited_as_a_refusal`).
    async fn get_passkey_request(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(u64, String), AgentError> {
        // One look at the caller and the desk: `Some(None)` is the window with a page's question.
        let read = |desk: &Desk, uid| match desk.read(uid) {
            Some(waiting) => Some(Some(waiting)),
            None => desk.question(uid).map(|_| None),
        };
        let (caller, found) = self.window_asks(&header, connection, read).await;
        let (_, _, waiting) = self.api().audited(&caller, found).map_err(to_bus)?;
        let waiting = waiting.ok_or_else(|| to_bus(ApiError::Denied))?;
        Ok((waiting.request, waiting.rp_id))
    }

    /// Tells the prompt window which accounts the person can pick for request `request`, newest
    /// first: the number within this request, the account name, the display name, and when the
    /// passkey was made in seconds since the Unix epoch. Empty when there is nothing to pick. Only
    /// the window the Agent started for that request gets an answer
    /// (`only_the_agents_own_window_learns_the_account_names`; ADR-0020, amendment of 2026-12-23).
    async fn get_passkey_accounts(
        &self,
        request: u64,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<Vec<(u32, String, String, u64)>, AgentError> {
        let (caller, found) = self.window_request(&header, connection).await;
        let accounts = found.and_then(|(_, _, waiting)| {
            if waiting.request != request {
                return Err(ApiError::Denied);
            }
            Ok((0_u32..)
                .zip(waiting.accounts)
                .map(|(number, a)| (number, a.name, a.display_name, a.created_at))
                .collect())
        });
        self.api().audited(&caller, accounts).map_err(to_bus)
    }

    /// Tells the prompt window which notices to show for request `request`, as short codes
    /// (`linuxhello_dbus::passkey_notice`). Only the window the Agent started for that request gets
    /// an answer (`only_the_agents_own_window_learns_the_notices`; ADR-0018, amendment of
    /// 2026-12-23).
    async fn get_passkey_notices(
        &self,
        request: u64,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<Vec<String>, AgentError> {
        let (caller, found) = self.window_request(&header, connection).await;
        let notices = found.and_then(|(_, _, waiting)| {
            if waiting.request != request {
                return Err(ApiError::Denied);
            }
            Ok(waiting.notices.iter().map(ToString::to_string).collect())
        });
        self.api().audited(&caller, notices).map_err(to_bus)
    }

    /// The person picked account `account` for request `request` in the prompt window. It counts
    /// once, and only from the window the Agent started for that request. It is no gesture: the
    /// request goes on waiting for one.
    async fn choose_passkey_account(
        &self,
        request: u64,
        account: u32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        let (caller, found) = self.window_request(&header, connection).await;
        let chosen = found.and_then(|(desk, uid, _)| {
            let account = usize::try_from(account).map_err(|_| ApiError::InvalidArgument)?;
            desk.choose(uid, request, account)
        });
        self.api().audited(&caller, chosen).map_err(to_bus)
    }

    /// Tells the prompt window which methods can answer request `request` now, by their names on the
    /// bus: none before the account is picked, `fingerprint` only while the reader waits for a finger, `fingerprint-starting` while it is
    /// being started, and `pin` when it takes a PIN. Only the
    /// window the Agent started for that request gets an answer
    /// (`the_window_learns_whether_the_reader_runs`).
    async fn get_passkey_methods(
        &self,
        request: u64,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<Vec<String>, AgentError> {
        let (caller, found) = self.window_request(&header, connection).await;
        let methods = found.and_then(|(_, _, waiting)| {
            if waiting.request != request {
                return Err(ApiError::Denied);
            }
            let reader = match waiting.reader {
                Reader::Off => None,
                Reader::Starting => Some(FINGERPRINT_STARTING),
                Reader::Ready => Some(AuthMethod::Fingerprint.as_wire()),
            };
            let pin =
                (waiting.takes_pin && waiting.takes_gesture()).then_some(AuthMethod::Pin.as_wire());
            Ok(reader.into_iter().chain(pin).map(String::from).collect())
        });
        self.api().audited(&caller, methods).map_err(to_bus)
    }

    /// The person refused request `request` in the prompt window. Only the window the Agent started
    /// for that request may say so.
    async fn refuse_passkey_request(
        &self,
        request: u64,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        let (caller, found) = self.window_request(&header, connection).await;
        let refused =
            found.and_then(|(desk, uid, _)| desk.answer(uid, request, Err(NoGesture::Refused)));
        self.api().audited(&caller, refused).map_err(to_bus)
    }

    /// Announces that the prompt window is about to send one PIN on the PIN socket, for request
    /// `request`. Only the window the Agent started for that request may say so, not before the
    /// account is picked and not while the PIN is paused (P-36), and the PIN
    /// reaches that request alone (`a_pin_from_the_window_reaches_its_request`). The call carries
    /// the request's number and nothing secret (ADR-0021).
    async fn expect_passkey_pin(
        &self,
        request: u64,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        let (caller, found) = self.window_request(&header, connection).await;
        let (_, process) = caller_and_process(connection, header.sender(), &self.callers).await;
        let announced = found.and_then(|(_, uid, waiting)| {
            if waiting.request != request || !waiting.takes_gesture() || waiting.pin_paused() {
                return Err(ApiError::Denied);
            }
            let pid = process.ok_or(ApiError::Denied)?;
            let socket = self.pin_socket.as_deref().ok_or(ApiError::Unavailable)?;
            socket
                .expect(Process { uid, pid }, uid, pin_target(uid, request))
                .map_err(|_| ApiError::LimitReached)
        });
        self.api().audited(&caller, announced).map_err(to_bus)
    }

    /// Tells the prompt window which question of a settings page it must show: the question's number, and the
    /// code of what the PIN is for (`linuxhello_dbus::pin_reason`). A number takes one PIN: after a wrong one
    /// the same question has a new number, and `Denied` means that it has ended. Only the window the Agent
    /// started for the caller's question gets an answer (ADR-0034, amendment of 2026-12-29).
    async fn get_pin_request(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(u64, String), AgentError> {
        let (caller, found) = self.window_question(&header, connection).await;
        let (_, _, question) = self.api().audited(&caller, found).map_err(to_bus)?;
        Ok((question.request, question.reason.to_string()))
    }

    /// Announces that the prompt window is about to send one PIN on the PIN socket, for question `request` of a
    /// settings page. Only the window the Agent started for that question may say so, and the PIN reaches that
    /// change alone. The call carries the number and nothing secret (ADR-0021).
    async fn expect_requested_pin(
        &self,
        request: u64,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        let (caller, found) = self.window_question(&header, connection).await;
        let (_, process) = caller_and_process(connection, header.sender(), &self.callers).await;
        let announced = found.and_then(|(_, uid, question)| {
            if question.request != request {
                return Err(ApiError::Denied);
            }
            let pid = process.ok_or(ApiError::Denied)?;
            let socket = self.pin_socket.as_deref().ok_or(ApiError::Unavailable)?;
            socket
                .expect(Process { uid, pid }, uid, question.target)
                .map_err(|_| ApiError::LimitReached)
        });
        self.api().audited(&caller, announced).map_err(to_bus)
    }

    /// The person refused question `request` of a settings page in the prompt window. The change ends without an
    /// effect. Only the window the Agent started for that question may say so.
    async fn refuse_pin_request(
        &self,
        request: u64,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        let (caller, found) = self.window_question(&header, connection).await;
        let refused = found.and_then(|(desk, uid, _)| desk.refuse_question(uid, request));
        self.api().audited(&caller, refused).map_err(to_bus)
    }

    /// Returns the conditions that affect the caller, each as code, severity and sentence.
    async fn get_status(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<Vec<(String, String, String)>, AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let key = self.key_answer(caller.uid).await;
        self.api().get_status_with(caller, key).map_err(to_bus)
    }

    /// Returns the conditions of the prompt's user that may be shown at the prompt in `context`,
    /// to the connection that opened it (ADR-0024 amendment of 2026-11-21).
    async fn get_prompt_status(
        &self,
        prompt_id: &str,
        context: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<Vec<(String, String, String)>, AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let subject = self.api().prompt_subject(&caller, prompt_id);
        let key = self.key_answer(subject).await;
        // Waited for only a moment: the screen must not wait for a TPM that closes a window.
        let typed = match (subject, self.openings.clone()) {
            (Some(uid), Some(openings)) => off_thread(move || {
                PinTyped::ask(move || openings.pin_typed_since_start(uid)).within(QUICK_ANSWER)
            })
            .await
            .flatten(),
            _ => None,
        };
        self.api()
            .get_prompt_status_after_start(caller, prompt_id, context, key, typed)
            .map_err(to_bus)
    }

    /// Returns the same conditions with the loader's detail; only root may call it.
    async fn get_status_details(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<Vec<(String, String, String, String)>, AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        let key = self.key_answer(caller.uid).await;
        self.api()
            .get_status_details_with(caller, key)
            .map_err(to_bus)
    }

    /// Returns the policy that applies to the caller as TOML text, and the paths an
    /// administrator manages.
    async fn get_effective_policy(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(String, Vec<String>), AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        self.api().get_effective_policy(caller).map_err(to_bus)
    }

    /// Returns the shortest and longest PIN, and the character classes that are required and
    /// those that are disallowed.
    async fn get_pin_rules(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(u32, u32, Vec<String>, Vec<String>), AgentError> {
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        self.api()
            .get_pin_rules(caller)
            .map(|r| (r.min_length, r.max_length, r.required, r.disallowed))
            .map_err(to_bus)
    }

    /// Replaces the caller's user policy layer with `text`, or removes it when `text` is empty, on
    /// a prompt the caller opened for itself, and only after the caller's PIN, sent on the PIN
    /// socket for that prompt, was checked (ADR-0018, amendment of 2026-12-06;
    /// `user_policy_change_without_fresh_verification_is_refused`). A text that is too large or
    /// that the schema refuses is refused at the call, before any PIN is asked
    /// (`a_policy_text_the_schema_refuses_is_refused_before_any_pin`). The call then makes the
    /// checks `ChangePin` makes and returns at once; the end is the prompt's `Result`: `success`
    /// once the layer is stored, otherwise the outcome of the PIN check, or `failure` when the
    /// store refuses the text (`a_policy_that_leaves_a_context_unusable_ends_in_failure_after_the_pin`).
    async fn set_user_policy(
        &self,
        prompt_id: &str,
        text: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<(), AgentError> {
        self.tick(connection).await;
        let caller = caller_of(connection, header.sender(), &self.callers).await;
        // The text first, so that a typing mistake costs no PIN entry.
        if text.len() > MAX_POLICY_BYTES {
            return Err(to_bus(ApiError::InvalidArgument));
        }
        if !text.is_empty() {
            parse_layer(text).map_err(|message| to_bus(ApiError::InvalidPolicy(message)))?;
        }
        let api = Arc::clone(&self.api);
        let text = text.to_string();
        self.start_after_pin(caller, prompt_id, Action::PolicyChange, move |_| {
            // The shared request layer is held only for the write.
            api.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .set_user_policy(caller, &text)
                .is_ok()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{off_thread_counted, MAX_PROBES};
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    #[test]
    fn work_done_off_the_bus_thread_comes_back() {
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        let answer = futures_lite::future::block_on(off_thread_counted(&RUNNING, || 41 + 1));
        assert_eq!(answer, Some(42));
    }

    #[test]
    fn work_that_panics_is_nobody_can_tell() {
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        let answer: Option<u8> =
            futures_lite::future::block_on(off_thread_counted(&RUNNING, || {
                panic!("the probe failed")
            }));
        assert_eq!(answer, None);
    }

    /// R-20, #362: a flood of status calls while the TPM provider is slow makes no more than
    /// `MAX_PROBES` threads; the rest are answered "nobody can tell" at once.
    #[test]
    fn no_more_than_four_probes_run_at_once() {
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        // Six callers at once, each waiting on a probe that takes half a second.
        let callers: Vec<_> = (0..MAX_PROBES + 2)
            .map(|_| {
                std::thread::spawn(|| {
                    futures_lite::future::block_on(off_thread_counted(&RUNNING, || {
                        std::thread::sleep(Duration::from_millis(500));
                        true
                    }))
                })
            })
            .collect();
        let answers: Vec<Option<bool>> = callers.into_iter().map(|c| c.join().unwrap()).collect();
        assert_eq!(
            answers.iter().filter(|a| a.is_some()).count(),
            MAX_PROBES,
            "{answers:?}"
        );
        // Every place is given back: the next call runs.
        let next = futures_lite::future::block_on(off_thread_counted(&RUNNING, || 1));
        assert_eq!(next, Some(1));
    }
}
