//! `policy effective [--user <name|uid>] [--json]`: the rules in force for one person, for people
//! and, with `--json`, for tools.
//!
//! Without `--user` it asks the running Agent about the caller with one call, `GetEffectivePolicy`,
//! and needs no root. The Agent names no file there, so the command says that the policy failed
//! closed but not why (`own_rules_that_failed_closed_are_said_without_a_file_name`). With `--user`
//! it reads the policy files as root through the Agent's own loader, like `status --user`, and gives
//! the reason. What cannot be read is a failure, never the built-in rules
//! (`without_an_agent_the_own_rules_are_not_guessed_and_the_exit_code_is_1`,
//! `files_that_cannot_be_opened_are_a_failure_not_a_pin_only_policy`). It never writes.

use std::io::{ErrorKind, Write};
use std::path::Path;

use linuxhello_agent::policy::{load, Setting, UserPolicyStore};
use linuxhello_dbus::status;

use crate::ask;
use crate::probe::Host;

/// The number of the JSON format, its first field. A change that breaks a reader raises it.
const FORMAT: u32 = 1;

/// The usage line of this command.
const USAGE: &str = "usage: linuxhello-ctl policy effective [--user <name|uid>] [--json]";

/// The rules in force for one person.
struct Rules {
    /// Whose rules they are; `None` when the caller's own number cannot be read.
    uid: Option<u32>,
    /// Whether the policy failed closed, so that only the PIN works.
    pin_only: bool,
    /// Why it failed closed, for the administrator; the Agent does not tell a user.
    reason: Option<String>,
    /// Every setting: its key, its value as a policy file writes it, and whether an administrator
    /// set it.
    settings: Vec<Setting>,
}

/// Where the files are that `--user` reads.
pub struct Files<'a> {
    /// The administrator's policy directory.
    pub admin_dir: &'a Path,
    /// Who must own it.
    pub admin_owner_uid: u32,
    /// The Agent's directory of the users' layers.
    pub user_root: &'a Path,
    /// The text of `/etc/passwd`, to resolve a name.
    pub passwd: &'a str,
}

/// Runs the command with `words`, the words after `policy effective`, and returns the exit code:
/// 0 when the rules were printed, also those of a policy that failed closed; 1 when they cannot be
/// read; 2 for wrong usage.
pub fn run(
    words: &[String],
    host: &dyn Host,
    files: &Files<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let mut words: Vec<&str> = words.iter().map(String::as_str).collect();
    let json = words.contains(&"--json");
    if let Some(at) = words.iter().position(|word| *word == "--json") {
        words.remove(at);
    }
    let rules = match words.as_slice() {
        [] => own(host),
        ["--user", user] => match super::resolve_user(user, files.passwd) {
            Some(uid) => of_user(files, uid),
            None => {
                let _ = writeln!(err, "not a number or a local account name\n{USAGE}");
                return 2;
            }
        },
        _ => {
            let _ = writeln!(err, "{USAGE}");
            return 2;
        }
    };
    let printed = match rules {
        Ok(rules) if json => write_json(&rules, out),
        Ok(rules) => write_text(&rules, out),
        Err(why) => {
            let _ = writeln!(err, "{why}");
            return 1;
        }
    };
    u8::from(printed.is_err())
}

/// The caller's own rules, from the running Agent.
///
/// # Errors
///
/// A sentence for the person when the Agent does not answer one of the two questions.
fn own(host: &dyn Host) -> Result<Rules, String> {
    let (Some((text, managed)), Some(conditions)) = (host.agent_policy(), ask::get_status(host))
    else {
        return Err(
            "The Linux Hello Agent did not answer. An administrator can read the files with --user."
                .to_string(),
        );
    };
    let settings = text
        .lines()
        .filter_map(|line| line.split_once(" = "))
        .map(|(path, value)| Setting {
            path: path.to_string(),
            value: value.to_string(),
            managed: managed.iter().any(|m| m == path),
        })
        .collect();
    Ok(Rules {
        uid: ask::own_uid(host),
        pin_only: conditions.iter().any(|c| c.code == status::POLICY_PIN_ONLY),
        reason: None,
        settings,
    })
}

/// The rules of `uid`, from the policy files.
///
/// # Errors
///
/// A sentence when the user's layer cannot be examined, which is what happens without root: the
/// loader would call that a policy that failed closed, which is not true of the running Agent.
fn of_user(files: &Files<'_>, uid: u32) -> Result<Rules, String> {
    let path = UserPolicyStore::new(files.user_root).path(uid);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            return Err(format!(
                "{}: {e} (run as root if this is a permission error)",
                path.display()
            ))
        }
        _ => {}
    }
    let view = load(files.admin_dir, &path, files.admin_owner_uid).effective();
    Ok(Rules {
        uid: Some(uid),
        pin_only: view.pin_only_reason.is_some(),
        reason: view.pin_only_reason,
        settings: view.settings,
    })
}

/// One line per setting, after a sentence when the policy failed closed.
fn write_text(rules: &Rules, out: &mut dyn Write) -> std::io::Result<()> {
    if rules.pin_only {
        writeln!(out, "{}", status::POLICY_PIN_ONLY_SENTENCE)?;
        if let Some(reason) = &rules.reason {
            writeln!(out, "  detail: {}", super::printable(reason))?;
        }
    }
    for setting in &rules.settings {
        let by = if setting.managed {
            "  (set by the administrator)"
        } else {
            ""
        };
        writeln!(out, "{} = {}{by}", setting.path, setting.value)?;
    }
    Ok(())
}

/// The rules as one JSON object. A value is written as it stands: a number, a boolean, a quoted name
/// and a list of quoted names look the same in a policy file and in JSON, and the policy schema
/// allows no name that needs an escape.
fn write_json(rules: &Rules, out: &mut dyn Write) -> std::io::Result<()> {
    let uid = rules.uid.map_or("null".to_string(), |uid| uid.to_string());
    let reason = rules.reason.as_deref().map_or("null".to_string(), string);
    writeln!(out, "{{\n  \"format\": {FORMAT},\n  \"uid\": {uid},")?;
    writeln!(
        out,
        "  \"pin_only\": {},\n  \"reason\": {reason},",
        rules.pin_only
    )?;
    write!(out, "  \"settings\": [")?;
    for (i, setting) in rules.settings.iter().enumerate() {
        write!(
            out,
            "{}\n    {{\"key\": {}, \"value\": {}, \"managed\": {}}}",
            if i == 0 { "" } else { "," },
            string(&setting.path),
            setting.value,
            setting.managed
        )?;
    }
    writeln!(out, "\n  ]\n}}")
}

/// `text` as a JSON string: the quote, the backslash and every character that [`super::printable`]
/// calls unsafe on a terminal are escaped, and newline and tab too
/// (`json_escapes_what_a_reason_can_hold`).
fn string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        let plain = c == ' ' || (super::printable(c.encode_utf8(&mut [0; 4])).chars().eq([c]));
        if matches!(c, '"' | '\\') {
            out.push('\\');
            out.push(c);
        } else if plain && !c.is_control() {
            out.push(c);
        } else {
            // Every such character is below U+10000, so one escape holds it.
            out.push_str(&format!("\\u{:04x}", u32::from(c)));
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::Reported;
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    /// A machine whose Agent gives these answers.
    #[derive(Default)]
    struct Agent {
        /// The answer to `GetEffectivePolicy`.
        policy: Option<(String, Vec<String>)>,
        /// The answer to `GetStatus`.
        status: Option<Vec<Reported>>,
    }

    impl Host for Agent {
        fn agent_status(&self) -> Option<Vec<Reported>> {
            self.status.clone()
        }
        fn agent_policy(&self) -> Option<(String, Vec<String>)> {
            self.policy.clone()
        }
        fn unit_active(&self, _unit: &str) -> Option<bool> {
            panic!("the command asks no unit")
        }
        fn fingerprint_reader(&self) -> Option<bool> {
            panic!("the command asks no reader")
        }
        fn read(&self, _path: &Path) -> Option<String> {
            Some("Uid:\t1000\t1000\t1000\t1000\n".to_string())
        }
    }

    /// An Agent that answers with two settings, one of them the administrator's.
    fn answering() -> Agent {
        Agent {
            policy: Some((
                "context.sudo.methods = [\"pin\", \"fingerprint\"]\npin.min_length = 8\n".into(),
                vec!["pin.min_length".into()],
            )),
            status: Some(Vec::new()),
        }
    }

    /// A directory with an administrator's file `10-site.toml` of this text, and the layers of the
    /// users (uid, text).
    fn files(admin: &str, users: &[(u32, &str)]) -> tempfile::TempDir {
        let dir = crate::private_tempdir();
        let policy_d = dir.path().join("policy.d");
        fs::create_dir(&policy_d).unwrap();
        fs::set_permissions(&policy_d, fs::Permissions::from_mode(0o755)).unwrap();
        let site = policy_d.join("10-site.toml");
        fs::write(&site, admin).unwrap();
        fs::set_permissions(&site, fs::Permissions::from_mode(0o644)).unwrap();
        for (uid, text) in users {
            let path = UserPolicyStore::new(dir.path().join("users")).path(*uid);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        dir
    }

    /// Runs the command and returns (exit code, stdout, stderr).
    fn go(host: &dyn Host, dir: &Path, words: &[&str]) -> (u8, String, String) {
        let words: Vec<String> = words.iter().map(ToString::to_string).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(
            &words,
            host,
            &Files {
                admin_dir: &dir.join("policy.d"),
                admin_owner_uid: fs::metadata(dir).map_or(0, |m| m.uid()),
                user_root: &dir.join("users"),
                passwd: "anna:x:1000:1000::/home/anna:/bin/sh\n",
            },
            &mut out,
            &mut err,
        );
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    /// A directory that does not exist: the own rules must not depend on it.
    fn nowhere() -> &'static Path {
        Path::new("/nonexistent")
    }

    #[test]
    fn own_rules_come_from_the_agent_with_what_an_administrator_set() {
        let (code, out, err) = go(&answering(), nowhere(), &[]);
        assert_eq!((code, err.as_str()), (0, ""));
        assert_eq!(
            out,
            "context.sudo.methods = [\"pin\", \"fingerprint\"]\n\
             pin.min_length = 8  (set by the administrator)\n"
        );
    }

    #[test]
    fn without_an_agent_the_own_rules_are_not_guessed_and_the_exit_code_is_1() {
        let silent_on_status = Agent {
            status: None,
            ..answering()
        };
        let silent_on_policy = Agent {
            policy: None,
            ..answering()
        };
        for host in [Agent::default(), silent_on_status, silent_on_policy] {
            for words in [&[][..], &["--json"]] {
                let (code, out, err) = go(&host, nowhere(), words);
                assert_eq!((code, out.as_str()), (1, ""));
                assert!(err.contains("did not answer"), "{err}");
            }
        }
    }

    #[test]
    fn rules_of_a_user_are_read_from_the_files() {
        let dir = files(
            "[pin]\nmin_length = 8\n",
            &[(1000, "[pin]\nhistory = 3\n"), (1001, "")],
        );
        // An Agent that is not there: the files are enough.
        for user in ["anna", "1000"] {
            let (code, out, err) = go(&Agent::default(), dir.path(), &["--user", user]);
            assert_eq!((code, err.as_str()), (0, ""));
            assert!(
                out.contains("pin.min_length = 8  (set by the administrator)\n"),
                "{out}"
            );
            assert!(out.contains("pin.history = 3\n"), "{out}");
        }
        let (_, out, _) = go(&Agent::default(), dir.path(), &["--user", "1001"]);
        assert!(out.contains("pin.history = 0\n"), "{out}");
    }

    #[test]
    fn a_policy_that_failed_closed_is_said_with_its_reason() {
        let dir = files("[pin]\nmin_lenght = 8\n", &[]);
        let (code, out, _) = go(&Agent::default(), dir.path(), &["--user", "1000"]);
        assert_eq!(code, 0);
        assert!(out.starts_with(status::POLICY_PIN_ONLY_SENTENCE), "{out}");
        assert!(out.contains("10-site.toml: does not parse"), "{out}");
        assert!(
            out.contains("context.sudo.methods = [\"pin\"]\n"),
            "the rules that hold then: {out}"
        );
        let (_, json, _) = go(&Agent::default(), dir.path(), &["--user", "1000", "--json"]);
        assert!(json.contains("\"pin_only\": true"), "{json}");
        assert!(json.contains("10-site.toml: does not parse\",\n"), "{json}");
    }

    #[test]
    fn own_rules_that_failed_closed_are_said_without_a_file_name() {
        let host = Agent {
            status: Some(vec![Reported {
                code: status::POLICY_PIN_ONLY.into(),
                severity: "severe".into(),
                sentence: status::POLICY_PIN_ONLY_SENTENCE.into(),
            }]),
            ..answering()
        };
        let (code, out, _) = go(&host, nowhere(), &[]);
        assert_eq!(code, 0);
        assert!(out.starts_with(status::POLICY_PIN_ONLY_SENTENCE), "{out}");
        assert!(!out.contains("detail"), "{out}");
        let (_, json, _) = go(&host, nowhere(), &["--json"]);
        assert!(
            json.contains("\"pin_only\": true,\n  \"reason\": null,"),
            "{json}"
        );
    }

    #[test]
    fn files_that_cannot_be_opened_are_a_failure_not_a_pin_only_policy() {
        let dir = files("", &[(1000, "")]);
        // A file where the directory of the users should be: the layer cannot be examined, for root
        // too, unlike a directory without permissions.
        fs::remove_dir_all(dir.path().join("users")).unwrap();
        fs::write(dir.path().join("users"), "").unwrap();
        let (code, out, err) = go(&Agent::default(), dir.path(), &["--user", "1000"]);
        assert_eq!((code, out.as_str()), (1, ""));
        assert!(err.contains("run as root"), "{err}");
    }

    #[test]
    fn json_has_its_format_number_and_one_object_per_setting() {
        let (code, out, err) = go(&answering(), nowhere(), &["--json"]);
        assert_eq!((code, err.as_str()), (0, ""));
        assert_eq!(
            out,
            r#"{
  "format": 1,
  "uid": 1000,
  "pin_only": false,
  "reason": null,
  "settings": [
    {"key": "context.sudo.methods", "value": ["pin", "fingerprint"], "managed": false},
    {"key": "pin.min_length", "value": 8, "managed": true}
  ]
}
"#
        );
        let dir = files("", &[]);
        for words in [["--json", "--user", "1000"], ["--user", "1000", "--json"]] {
            assert_eq!(go(&Agent::default(), dir.path(), &words).0, 0);
        }
    }

    #[test]
    fn json_escapes_what_a_reason_can_hold() {
        assert_eq!(string("plain é ✓ 🙂"), "\"plain é ✓ 🙂\"");
        assert_eq!(string("a\"b\\c"), r#""a\"b\\c""#);
        assert_eq!(
            string("\n\t\u{1b}\u{7f}\u{9b}\u{202e}"),
            r#""\u000a\u0009\u001b\u007f\u009b\u202e""#
        );
    }

    #[test]
    fn unknown_words_and_users_are_usage_errors_with_exit_2() {
        for words in [
            &["--user"][..],
            &["--user", "nobody-here"],
            &["--jsn"],
            &["--json", "--json"],
            &["--user", "1000", "x"],
        ] {
            let (code, out, err) = go(&answering(), nowhere(), words);
            assert_eq!((code, out.as_str()), (2, ""), "{words:?}");
            assert!(err.contains("policy effective"), "{err}");
        }
    }
}
