//! The administrator's commands `status` and `doctor`: what is wrong with the policy files,
//! in the words the user and the administrator read.
//!
//! C4 component: `cliCommands` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))
//!
//! `status --user` and `doctor` read the policy files on disk through the Agent's own loader and
//! need no running Agent; `status` without `--user` is the exception: it asks the running Agent
//! with one call, `GetStatus`, and falls back to the files when the Agent does not answer. Neither
//! command writes (`status_and_doctor_never_write`). ADR-0018 says that only the Agent reads and writes a user's
//! layer; like `policy show` and `policy reset`, these commands are the administrator's offline
//! exception to that sentence.
//!
//! Every condition has one code from a closed set, a severity and one fixed sentence
//! (`status_prints_one_line_per_condition_with_code_severity_and_sentence`). `status` never prints a
//! file name or a path (`status_never_prints_a_file_name`); `doctor` names the file in `detail`.
//! A fact that cannot be read is a condition of its own, never a clean result
//! (`doctor_reports_an_unreadable_state_directory_as_a_condition_not_a_clean_run`).
//!
//! `status` without `--user` asks the running Agent (`GetStatus`) and falls back to the policy
//! files with `agent-unreachable` (`an_agent_that_does_not_answer_is_a_condition_and_the_files_are_read`);
//! `status --user` probes nothing (`status_probes_nothing`). `doctor` probes the policy files and
//! four machine facts: the Agent unit, the AppArmor profile, the fingerprint service, and Howdy.
//!
//! Both also read the Agent's file of wrong PINs offline: `status --user` shows that user's
//! `pin-locked` with the minutes left (`status_for_a_user_whose_pin_is_locked_says_for_how_long`),
//! `doctor` every locked user (`doctor_names_each_locked_user`), and a file that cannot be trusted
//! is `pin-lock-damaged`, never a clean result (#215). A file that the caller may not open, as without
//! root, is neither damaged nor sound: it is a fact that could not be checked
//! (`a_file_that_may_not_be_opened_is_a_fact_not_checked_and_not_a_fault`, #905).
//!
//! With `--json` both print the same conditions as one JSON object, for tools
//! (`json_changes_no_exit_code`).
//!
//! `doctor --before-firmware-update` names the users whose PIN key a cleared TPM would take away and
//! the websites whose passkeys go with it, and what to do before a firmware update (see `firmware`).

use std::io::{ErrorKind, Write};
use std::path::Path;

mod firmware;
pub mod notify;

use crate::ask::{self, Reported};
use crate::json;
use crate::probe::Host;
use linuxhello_agent::pinlock::service::MAX_LOCKOUT_SECS;
use linuxhello_agent::pinlock::store::PinLockFile;
use linuxhello_agent::pinlock::PinLockError;
use linuxhello_agent::policy::{load, Policy, UserPolicyStore};
use linuxhello_dbus::status;

/// The usage line printed on every usage error.
const USAGE: &str =
    "usage: linuxhello-ctl status [--user <name|uid>] [--json] | doctor [--json | --before-firmware-update]";

/// What `status` says when the running Agent reports no condition.
const NOTHING_TO_REPORT: &str = "Linux Hello is running. Nothing needs your attention.";

/// What `status --user` says when it finds no condition. It reads files and asks no Agent, so it does
/// not say that Linux Hello is running.
const NOTHING_IN_THE_FILES: &str =
    "Nothing needs attention in the policy or the PIN lock of this account.";

/// A path that cannot exist, so that loading "the admin layers alone" finds no user layer.
const NO_USER_LAYER: &str = "/nonexistent/linuxhello/policy.toml";

/// The list of loaded AppArmor profiles and their modes.
const APPARMOR_PROFILES: &str = "/sys/kernel/security/apparmor/profiles";

/// Howdy's configuration file: present when Howdy is installed.
const HOWDY_CONFIG: &str = "/etc/howdy/config.ini";

/// How serious a condition is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// Something the user waits out or fixes, and nothing is broken: a PIN locked for a while.
    Warning,
    /// A method or a context is lost, or a fact could not be established.
    Severe,
}

impl Severity {
    /// The word printed for the severity.
    fn word(self) -> &'static str {
        match self {
            Severity::Warning => "warning",
            Severity::Severe => "severe",
        }
    }
}

/// One thing that is wrong, as the user or the administrator reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    /// The stable code, one of the closed set.
    pub code: String,
    /// How serious the condition is.
    pub severity: Severity,
    /// The fixed user-level sentence for the code.
    pub sentence: String,
    /// What only an administrator sees: the loader's reason, which names the file.
    pub detail: Option<String>,
    /// The fixed fix sentence `doctor` prints.
    pub fix: &'static str,
}

/// The condition for a policy that failed to load.
fn pin_only(reason: &str) -> Condition {
    Condition {
        code: status::POLICY_PIN_ONLY.to_string(),
        severity: Severity::Severe,
        sentence: status::POLICY_PIN_ONLY_SENTENCE.to_string(),
        detail: Some(reason.to_string()),
        fix: "Fix or remove the file named above, then run doctor again.",
    }
}

/// The condition for a context that no method set can satisfy.
fn unsatisfiable(context: &str) -> Condition {
    Condition {
        code: format!("{}: {context}", status::CONTEXT_UNSATISFIABLE),
        severity: Severity::Severe,
        sentence: status::context_unsatisfiable_sentence(context),
        detail: None,
        fix: "Add a method to the context or lower its factors in the policy file.",
    }
}

/// The condition for the state directory when it cannot be listed.
fn state_directory_unreadable() -> Condition {
    Condition {
        code: "status-fact-unreadable: the state directory".to_string(),
        severity: Severity::Severe,
        sentence: "Could not read the state directory; see linuxhello-ctl doctor.".to_string(),
        detail: None,
        fix: "Run as root and check that the state directory exists.",
    }
}

/// A fact about the machine that `doctor` could not establish: a condition of its own, never a
/// clean result.
fn fact_unreadable(what: &str, fix: &'static str) -> Condition {
    Condition {
        code: format!("status-fact-unreadable: {what}"),
        severity: Severity::Severe,
        sentence: format!("Could not check {what}; see linuxhello-ctl doctor."),
        detail: None,
        fix,
    }
}

/// The four facts about the machine that `doctor` probes through `host`: the Agent unit (asked of
/// systemd over the bus), the AppArmor profile list (a file), the fingerprint service (asked of
/// fprintd over the bus) and Howdy (a file). A probe only reads, and starts no program
/// (`doctor_probes_only_the_named_services_and_files`, ADR-0026).
fn machine_conditions(host: &dyn Host) -> Vec<Condition> {
    let mut found = Vec::new();

    match host.unit_active("linuxhello-agent.service") {
        None => found.push(fact_unreadable(
            "the agent unit",
            "Check that systemd and the system bus are running.",
        )),
        Some(true) => {}
        Some(false) => found.push(Condition {
            code: "agent-unit-inactive".to_string(),
            severity: Severity::Severe,
            sentence: "The Linux Hello Agent is not running.".to_string(),
            detail: None,
            fix: "Run `systemctl status linuxhello-agent` and read why it stopped.",
        }),
    }

    match host.read(Path::new(APPARMOR_PROFILES)) {
        None => found.push(fact_unreadable(
            "the AppArmor profile list",
            "Run as root on a system with AppArmor enabled.",
        )),
        Some(list) => {
            let line = list.lines().find(|l| l.starts_with("linuxhello-agent ("));
            let detail = match line {
                Some(l) if l.ends_with("(enforce)") => None,
                Some(_) => Some("in complain mode"),
                None => Some("not loaded"),
            };
            if let Some(detail) = detail {
                found.push(Condition {
                    code: "agent-profile-not-enforcing".to_string(),
                    severity: Severity::Severe,
                    sentence: "The Agent's AppArmor profile is not in enforce mode, so the Agent will not start.".to_string(),
                    detail: Some(detail.to_string()),
                    fix: "Load the profile and set it to enforce mode (`aa-enforce`), then start the unit.",
                });
            }
        }
    }

    match host.fingerprint_reader() {
        None => found.push(fact_unreadable(
            "the fingerprint service",
            "Check that the system bus is running.",
        )),
        Some(true) => {}
        Some(false) => found.push(Condition {
            code: "method-unavailable: fingerprint".to_string(),
            severity: Severity::Severe,
            sentence: "Fingerprint sign-in is unavailable because the fingerprint service reports no device.".to_string(),
            detail: None,
            fix: "Install `fprintd` and check that the reader is listed by `fprintd-list`.",
        }),
    }

    if host.read(Path::new(HOWDY_CONFIG)).is_none() {
        found.push(Condition {
            code: "method-unavailable: face".to_string(),
            severity: Severity::Severe,
            sentence: "Face sign-in is unavailable because Howdy is not installed.".to_string(),
            detail: None,
            fix: "Install Howdy and enrol a face, or remove the face method from the policy.",
        });
    }

    found
}

/// The condition for a user whose PIN is locked for `seconds` more, in the Agent's words.
fn pin_locked(seconds: u64) -> Condition {
    Condition {
        code: status::PIN_LOCKED.to_string(),
        severity: Severity::Warning,
        sentence: status::pin_locked_sentence(seconds),
        detail: None,
        fix: "Wait until the lockout ends, then use the right PIN; a forgotten PIN needs a reset.",
    }
}

/// The condition for a lockout file that cannot be trusted: the Agent refuses every PIN then.
fn pin_lock_damaged() -> Condition {
    Condition {
        code: status::PIN_LOCK_DAMAGED.to_string(),
        severity: Severity::Severe,
        sentence: status::PIN_LOCK_DAMAGED_SENTENCE.to_string(),
        detail: Some(format!("{PIN_LOCK_FILE_NAME} beside the state directory")),
        fix: "Check that the lockout file is a regular file, owned by the Agent's user, mode 0600.",
    }
}

/// The name of the Agent's file of wrong PINs, in the directory above the user layers
/// (`/var/lib/linuxhello/pinlock.toml` beside `/var/lib/linuxhello/users`).
const PIN_LOCK_FILE_NAME: &str = "pinlock.toml";

/// Why the PIN lockouts are not known.
enum LockoutsUnknown {
    /// The caller may not open the file, which says nothing about the file.
    NotOpened,
    /// The file cannot be trusted; the Agent refuses every PIN then.
    Damaged,
}

impl LockoutsUnknown {
    /// The condition for it.
    fn condition(&self) -> Condition {
        match self {
            LockoutsUnknown::NotOpened => fact_unreadable("the PIN lock", AS_ROOT),
            LockoutsUnknown::Damaged => pin_lock_damaged(),
        }
    }
}

/// The fix for a file that only root and the Agent may open.
const AS_ROOT: &str = "Run the command as root.";

/// Whether the caller lacks the permission to open `path`. `false` when it can be opened, does not
/// exist or is something other than a file: the loader then says what is wrong with it.
fn may_not_open(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => std::fs::File::open(path).err(),
        Ok(_) => None,
        Err(e) => Some(e),
    }
    .is_some_and(|e| e.kind() == ErrorKind::PermissionDenied)
}

/// The PIN lockouts in force, read offline from the Agent's lockout file beside `user_root`:
/// every locked uid with the seconds left, ascending by uid. No file means no lockout. A file that
/// cannot be trusted (not owned by the owner of the state directory, readable by others, not a
/// regular file, not parseable) is `Err`, never "no lockout"
/// (`a_lockout_file_that_cannot_be_trusted_is_reported_as_damaged_not_as_no_lock`), and so is one
/// that the caller may not open.
///
/// The times in the file are the Agent's: the wall clock it read at start, advanced by the boot
/// clock. This reads the system clock, so a clock changed while the Agent runs makes the minutes
/// shown here differ from the Agent's; `status` without `--user` asks the Agent itself.
fn lockouts(user_root: &Path) -> Result<Vec<(u32, u64)>, LockoutsUnknown> {
    use std::os::unix::fs::MetadataExt;
    let Some(state) = user_root.parent() else {
        return Ok(Vec::new());
    };
    let owner = match std::fs::metadata(state) {
        Ok(meta) => meta.uid(),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            return Err(LockoutsUnknown::NotOpened)
        }
        Err(_) => return Err(LockoutsUnknown::Damaged),
    };
    let file = state.join(PIN_LOCK_FILE_NAME);
    if may_not_open(&file) {
        return Err(LockoutsUnknown::NotOpened);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    // A limit no record reaches, so that reading starts no lockout of its own.
    let lock = PinLockFile::new(file, owner)
        .load(u32::MAX, 0, MAX_LOCKOUT_SECS, now)
        .map_err(|_| LockoutsUnknown::Damaged)?;
    Ok(lock
        .records()
        .into_iter()
        .filter_map(|r| match lock.check(r.uid, now) {
            Err(PinLockError::Locked { retry_after_secs }) => Some((r.uid, retry_after_secs)),
            _ => None,
        })
        .collect())
}

/// The lockout conditions of `uid`: its lock, or why the file says nothing about it.
fn lock_conditions_of(user_root: &Path, uid: u32) -> Vec<Condition> {
    match lockouts(user_root) {
        Ok(locked) => locked
            .into_iter()
            .filter(|(locked_uid, _)| *locked_uid == uid)
            .map(|(_, seconds)| pin_locked(seconds))
            .collect(),
        Err(why) => vec![why.condition()],
    }
}

/// The conditions of a loaded policy, in the fixed order: the PIN-only state first, then the
/// unsatisfiable contexts by name.
fn conditions_of(policy: &Policy) -> Vec<Condition> {
    let (layer, reason) = match policy {
        Policy::Effective(effective) => (&effective.layer, None),
        Policy::PinOnly(pin) => (&pin.layer, Some(pin.reason.as_str())),
    };
    let mut conditions: Vec<Condition> = reason.map(pin_only).into_iter().collect();
    let mut contexts: Vec<&String> = layer.context.keys().collect();
    contexts.sort();
    conditions.extend(
        contexts
            .into_iter()
            .filter(|context| policy.methods_for(context).unsatisfiable)
            .map(|context| unsatisfiable(context)),
    );
    conditions
}

/// Runs `status` or `doctor` on the policy files under `admin_dir` (owned by `admin_owner_uid`) and
/// the state directory `user_root`, resolving user names in `passwd` (the text of `/etc/passwd`).
///
/// Everything printed goes through `out` and `err`. The result is the exit code: 0 done, 1 `doctor`
/// found a failure (or, before a firmware update, could not read the state directory or a user's
/// list of passkeys), 2 usage error. `status` exits 0 also when it prints conditions: it informs, it
/// does not judge.
#[allow(clippy::too_many_arguments)]
pub fn run(
    args: &[String],
    host: &dyn Host,
    admin_dir: &Path,
    admin_owner_uid: u32,
    user_root: &Path,
    passwd: &str,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let mut words: Vec<&str> = args.iter().map(String::as_str).collect();
    let json = json::asked_for(&mut words);
    match words.as_slice() {
        ["status", "--user", user] => {
            let Some(uid) = crate::policy::resolve_user(user, passwd) else {
                return usage(err, "not a number or a local account name");
            };
            let found = conditions_in_the_files(admin_dir, admin_owner_uid, user_root, uid);
            print_status(&found, NOTHING_IN_THE_FILES, json, out);
            0
        }
        ["status"] => {
            let found = own_conditions(host, admin_dir, admin_owner_uid, user_root);
            print_status(&found, NOTHING_TO_REPORT, json, out);
            0
        }
        ["doctor"] => {
            let findings = findings(host, admin_dir, admin_owner_uid, user_root);
            if json {
                print_findings_as_json(&findings, out);
            } else {
                print_findings(&findings, out);
            }
            u8::from(!findings.is_empty())
        }
        ["doctor", "--before-firmware-update"] if !json => {
            firmware::run(user_root, passwd, out, err)
        }
        _ => usage(
            err,
            "expected: status, status --user <name|uid>, doctor or doctor --before-firmware-update",
        ),
    }
}

/// What the policy files and the file of wrong PINs say about `uid`, as a person may read it:
/// without the detail that names a file (`status_never_prints_a_file_name`). When the caller may not
/// open the layer of `uid`, that is said, and the administrator's files are read alone.
fn conditions_in_the_files(
    admin_dir: &Path,
    admin_owner_uid: u32,
    user_root: &Path,
    uid: u32,
) -> Vec<Reported> {
    let path = UserPolicyStore::new(user_root).path(uid);
    let mut conditions = if may_not_open(&path) {
        let admin = load(admin_dir, Path::new(NO_USER_LAYER), admin_owner_uid);
        let mut found = conditions_of(&admin);
        found.push(fact_unreadable("the settings of this account", AS_ROOT));
        found
    } else {
        conditions_of(&load(admin_dir, &path, admin_owner_uid))
    };
    conditions.extend(lock_conditions_of(user_root, uid));
    conditions.iter().map(reported).collect()
}

/// `status` without `--user`: the running Agent's conditions for the caller. When the Agent does
/// not answer, `agent-unreachable` and then what the policy files say about the caller, which is
/// the same as `status --user <the caller>` (ADR-0024, point 7).
fn own_conditions(
    host: &dyn Host,
    admin_dir: &Path,
    admin_owner_uid: u32,
    user_root: &Path,
) -> Vec<Reported> {
    if let Some(said) = ask::get_status(host) {
        return said;
    }
    let mut found = vec![Reported {
        code: ask::AGENT_UNREACHABLE.to_string(),
        severity: Severity::Severe.word().to_string(),
        sentence: ask::AGENT_UNREACHABLE_SENTENCE.to_string(),
    }];
    match ask::own_uid(host) {
        Some(uid) => found.extend(conditions_in_the_files(
            admin_dir,
            admin_owner_uid,
            user_root,
            uid,
        )),
        None => found.push(reported(&fact_unreadable(
            "the caller's user id",
            "Run `linuxhello-ctl status --user <name|uid>` instead.",
        ))),
    }
    found
}

/// `condition` without what only an administrator sees.
fn reported(condition: &Condition) -> Reported {
    Reported {
        code: condition.code.clone(),
        severity: condition.severity.word().to_string(),
        sentence: condition.sentence.clone(),
    }
}

/// The one line `status` prints for `condition`: code, severity, sentence.
fn line(condition: &Reported) -> String {
    format!(
        "{}  {}  {}",
        condition.code, condition.severity, condition.sentence
    )
}

/// The code, the severity and the sentence of `condition` as the first fields of a JSON object.
fn json_fields(condition: &Reported) -> String {
    format!(
        "\"code\": {}, \"severity\": {}, \"sentence\": {}",
        json::string(&condition.code),
        json::string(&condition.severity),
        json::string(&condition.sentence)
    )
}

/// Prints `objects`, the inside of one JSON object per condition, as the whole answer.
fn print_json(objects: &[String], out: &mut dyn Write) {
    let list: Vec<String> = objects
        .iter()
        .map(|fields| format!("\n    {{{fields}}}"))
        .collect();
    let _ = writeln!(
        out,
        "{{\n  \"format\": {},\n  \"conditions\": [{}\n  ]\n}}",
        json::FORMAT,
        list.join(",")
    );
}

/// Prints what `status` found: one line per condition, or `nothing` when there is none; with `json`
/// one object, whose list is then empty.
fn print_status(found: &[Reported], nothing: &str, json: bool, out: &mut dyn Write) {
    if json {
        return print_json(&found.iter().map(json_fields).collect::<Vec<_>>(), out);
    }
    if found.is_empty() {
        let _ = writeln!(out, "{nothing}");
    }
    for condition in found {
        let _ = writeln!(out, "{}", line(condition));
    }
}

/// What `doctor` finds, each with its scope, in the order it is printed: the admin layers, then every
/// stored user layer in ascending uid order, the PIN lockouts, and four machine facts. A user layer
/// that fails only because the admin layers failed (the same code and detail) is not reported again.
fn findings(
    host: &dyn Host,
    admin_dir: &Path,
    admin_owner_uid: u32,
    user_root: &Path,
) -> Vec<(String, Condition)> {
    let admin = conditions_of(&load(admin_dir, Path::new(NO_USER_LAYER), admin_owner_uid));
    let mut found: Vec<(String, Condition)> = Vec::new();
    let mut add = |scope: &str, conditions: Vec<Condition>| {
        found.extend(conditions.into_iter().map(|c| (scope.to_string(), c)));
    };
    add("admin", admin.clone());
    match stored_uids(user_root) {
        Ok(uids) => {
            let store = UserPolicyStore::new(user_root);
            for uid in uids {
                let policy = load(admin_dir, &store.path(uid), admin_owner_uid);
                let own = conditions_of(&policy)
                    .into_iter()
                    .filter(|c| {
                        !admin
                            .iter()
                            .any(|a| a.code == c.code && a.detail == c.detail)
                    })
                    .collect();
                add(&format!("uid {uid}"), own);
            }
        }
        Err(()) => add("state", vec![state_directory_unreadable()]),
    }
    match lockouts(user_root) {
        Ok(locked) => {
            for (uid, seconds) in locked {
                add(&format!("uid {uid}"), vec![pin_locked(seconds)]);
            }
        }
        Err(why) => add("state", vec![why.condition()]),
    }
    add("machine", machine_conditions(host));
    found
}

/// Prints what `doctor` found, each with its detail and its fix, or `ok`.
fn print_findings(findings: &[(String, Condition)], out: &mut dyn Write) {
    for (scope, condition) in findings {
        let _ = writeln!(out, "[{scope}] {}", line(&reported(condition)));
        if let Some(detail) = &condition.detail {
            let _ = writeln!(out, "  detail: {detail}");
        }
        let _ = writeln!(out, "  fix: {}", condition.fix);
    }
    if findings.is_empty() {
        let _ = writeln!(out, "ok");
    }
}

/// Prints what `doctor` found as one JSON object.
fn print_findings_as_json(findings: &[(String, Condition)], out: &mut dyn Write) {
    let objects: Vec<String> = findings
        .iter()
        .map(|(scope, condition)| {
            format!(
                "\"scope\": {}, {}, \"detail\": {}, \"fix\": {}",
                json::string(scope),
                json_fields(&reported(condition)),
                json::string_or_null(condition.detail.as_deref()),
                json::string(condition.fix)
            )
        })
        .collect();
    print_json(&objects, out);
}

/// The uids that have a stored layer under `root`, ascending. A directory that does not exist has
/// none; one that cannot be listed is `Err`. An entry whose name is not a decimal `u32` is skipped.
fn stored_uids(root: &Path) -> Result<Vec<u32>, ()> {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(()),
    };
    let store = UserPolicyStore::new(root);
    let mut uids: Vec<u32> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|uid| std::fs::symlink_metadata(store.path(*uid)).is_ok())
        .collect();
    uids.sort_unstable();
    Ok(uids)
}

/// Prints `why` and the usage line to `err` and returns the usage exit code, 2.
fn usage(err: &mut dyn Write, why: &str) -> u8 {
    let _ = writeln!(err, "{why}\n{USAGE}");
    2
}

#[cfg(test)]
mod tests;
