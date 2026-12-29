//! `policy check <file>...`: says whether policy files are good before an administrator places them
//! in `/etc/linuxhello/policy.d/`.
//!
//! One typo makes a policy file unparseable, and then only the PIN works on every computer that got
//! it. This command finds the typo first. It reads the files with the Agent's own parser and merges
//! them with the built-in defaults as the Agent does, so what it calls good is what the Agent loads
//! (`what_check_calls_good_the_agent_loads`). It needs neither root nor a running Agent and changes
//! nothing. It says nothing about the owner and the mode of the files: those count only where the
//! Agent reads them.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use rustix::fs::{Mode, OFlags};

use linuxhello_agent::policy::load::MAX_POLICY_FILE_BYTES;
use linuxhello_agent::policy::{merge, parse_layer, Contradiction, Layer, Policy};

/// The contexts a policy knows, in the order they are reported.
const CONTEXTS: [&str; 4] = ["login", "unlock", "sudo", "session"];

/// Checks `files`, each alone and then all together, and returns the exit code: 0 when all are
/// good, 1 when anything is wrong.
///
/// Every faulty file is reported, not only the first
/// (`every_faulty_file_is_reported_not_only_the_first`). The files are merged only when each of them
/// parses: without one of them the answer would be about other files than the ones named.
pub fn run(files: &[&str], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let mut layers = Vec::new();
    for file in files {
        let name = super::printable(file);
        match read(Path::new(file)) {
            Ok(layer) => {
                let _ = writeln!(out, "{name}: can be read and has no mistake in it");
                layers.push(layer);
            }
            Err(what) => {
                let _ = writeln!(err, "{name}: {}", super::printable(what.trim_end()));
            }
        }
    }
    if layers.len() < files.len() {
        let _ = writeln!(
            err,
            "Do not place these files: with a faulty file only the PIN works."
        );
        return 1;
    }
    let faults = faults_together(&layers);
    for fault in &faults {
        let _ = writeln!(err, "{fault}");
    }
    if faults.is_empty() {
        let _ = writeln!(out, "Good: Linux Hello would use these rules.");
        0
    } else {
        1
    }
}

/// Reads and parses one policy file.
///
/// The open does not block, so a FIFO is refused and cannot stall the command
/// (`a_missing_file_a_directory_a_fifo_and_a_file_that_is_too_large_are_faults`).
///
/// # Errors
///
/// What is wrong, in words for the administrator. A message of the parser quotes the file, which is
/// wanted here and never done in the journal.
fn read(path: &Path) -> Result<Layer, String> {
    let cannot = |e: std::io::Error| format!("cannot be read: {e}");
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file =
        File::from(rustix::fs::open(path, flags, Mode::empty()).map_err(|e| cannot(e.into()))?);
    if !file.metadata().map_err(cannot)?.is_file() {
        return Err("is not a regular file".to_string());
    }
    let mut bytes = Vec::new();
    file.take(MAX_POLICY_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(cannot)?;
    if u64::try_from(bytes.len()).map_or(true, |len| len > MAX_POLICY_FILE_BYTES) {
        return Err(format!(
            "is too large: the most is {MAX_POLICY_FILE_BYTES} bytes"
        ));
    }
    let text = String::from_utf8(bytes).map_err(|_| "is not UTF-8 text".to_string())?;
    // The parser's own message starts with the same words.
    parse_layer(&text).map_err(|e| e.trim_start_matches("TOML parse error: ").to_string())
}

/// What is wrong with files that are each good, once they apply together over the defaults: a
/// contradiction, or every context that needs more methods than it allows.
fn faults_together(layers: &[Layer]) -> Vec<String> {
    let effective = match merge(layers, None) {
        Ok(effective) => Policy::Effective(effective),
        Err(contradiction) => {
            return vec![format!(
                "The rules contradict each other: {}. Only the PIN would work.",
                describe(contradiction)
            )]
        }
    };
    CONTEXTS
        .iter()
        .filter_map(|context| {
            let rule = effective.methods_for(context);
            rule.unsatisfiable.then(|| {
                format!(
                    "Nobody could meet [context.{context}]: it asks for {} methods and allows only {}.",
                    rule.factors,
                    rule.methods.join(", ")
                )
            })
        })
        .collect()
}

/// A contradiction in words, by the keys the administrator wrote.
fn describe(contradiction: Contradiction) -> String {
    match contradiction {
        Contradiction::ClassConflict(class) => {
            format!("pin.{class} is \"required\" in one place and \"disallowed\" in another")
        }
        Contradiction::MaxLengthBelowMinLength => {
            "pin.max_length is smaller than pin.min_length (6 where no file sets it)".to_string()
        }
        Contradiction::AllClassesDisallowed => {
            "a PIN may contain no kind of character at all".to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    /// Writes `texts` as files `0.toml`, `1.toml`, ... into a new directory that the Agent's loader
    /// accepts too.
    fn files(texts: &[&str]) -> (tempfile::TempDir, Vec<String>) {
        let dir = crate::private_tempdir();
        let mut names = Vec::new();
        for (i, text) in texts.iter().enumerate() {
            let path = dir.path().join(format!("{i}.toml"));
            fs::write(&path, text).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            names.push(path.to_str().unwrap().to_string());
        }
        (dir, names)
    }

    /// Runs the whole command line `policy check <names>` and returns (exit code, stdout, stderr).
    fn check(names: &[String]) -> (u8, String, String) {
        let mut args = vec!["policy".to_string(), "check".to_string()];
        args.extend_from_slice(names);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let nowhere = Path::new("/nonexistent");
        let code = super::super::run(&args, nowhere, "", &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn good_files_are_named_good_with_exit_0() {
        let (_dir, names) = files(&["[pin]\nmin_length = 8\n", "", "[pin]\nhistory = 3\n"]);
        let (code, out, err) = check(&names);
        assert_eq!((code, err.as_str()), (0, ""));
        for name in &names {
            assert!(out.contains(name.as_str()), "{out}");
        }
        assert!(out.ends_with("Good: Linux Hello would use these rules.\n"));
    }

    #[test]
    fn the_example_policy_file_is_good() {
        let example = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../policy/policy.example.toml"
        );
        let (code, _, err) = check(&[example.to_string()]);
        assert_eq!((code, err.as_str()), (0, ""));
    }

    #[test]
    fn a_file_with_an_unknown_key_is_named_with_its_line_and_exit_1() {
        let (_dir, names) = files(&["[pin]\nmin_length = 8\nmin_lenght = 9\n"]);
        let (code, out, err) = check(&names);
        assert_eq!((code, out.as_str()), (1, ""));
        assert!(err.starts_with(&names[0]), "{err}");
        assert!(
            err.contains("line 3") && err.contains("min_lenght"),
            "{err}"
        );
        assert_eq!(err.matches("TOML parse error").count(), 1, "{err}");
    }

    #[test]
    fn a_value_out_of_range_is_named_by_its_key_with_exit_1() {
        let (_dir, names) = files(&["[pin]\nmin_length = 2\n"]);
        let (code, _, err) = check(&names);
        assert_eq!(code, 1);
        assert!(err.contains("pin.min_length must be 4–64, got 2"), "{err}");
    }

    #[test]
    fn every_faulty_file_is_reported_not_only_the_first() {
        let (_dir, names) = files(&["nonsense", "[pin]\nhistory = 1\n", "[pin]\nhistory = 99\n"]);
        let (code, out, err) = check(&names);
        assert_eq!(code, 1);
        assert!(
            err.contains(&names[0]) && err.contains(&names[2]) && !err.contains(&names[1]),
            "{err}"
        );
        assert!(!out.contains("Good:"), "{out}");
    }

    #[test]
    fn files_that_contradict_each_other_are_reported_with_exit_1() {
        for (texts, words) in [
            (
                vec![
                    "[pin]\nspecial = \"required\"\n",
                    "[pin]\nspecial = \"disallowed\"\n",
                ],
                "pin.special",
            ),
            (
                vec!["[pin]\nmin_length = 12\n", "[pin]\nmax_length = 8\n"],
                "pin.max_length",
            ),
            (
                vec!["[pin]\ndigits = \"disallowed\"\nlowercase = \"disallowed\"\nuppercase = \"disallowed\"\nspecial = \"disallowed\"\n"],
                "no kind of character",
            ),
        ] {
            let (_dir, names) = files(&texts);
            let (code, out, err) = check(&names);
            assert_eq!(code, 1, "{texts:?}");
            assert!(err.contains(words), "{err}");
            assert!(!out.contains("Good:"), "{out}");
        }
    }

    #[test]
    fn a_context_that_needs_more_methods_than_it_allows_is_reported_with_exit_1() {
        // Each file alone is good; biometrics off leaves only the PIN where two methods are needed.
        let (_dir, names) = files(&[
            "[context.sudo]\nmethods = [\"pin\", \"fingerprint\"]\nfactors = 2\n",
            "[methods]\nbiometrics_allowed = false\n",
        ]);
        assert_eq!(check(&names[..1]).0, 0);
        assert_eq!(check(&names[1..]).0, 0);
        let (code, out, err) = check(&names);
        assert_eq!(code, 1);
        assert!(
            err.contains("[context.sudo]") && err.contains("2 methods"),
            "{err}"
        );
        assert!(!out.contains("Good:"), "{out}");
    }

    #[test]
    fn a_missing_file_a_directory_a_fifo_and_a_file_that_is_too_large_are_faults() {
        let (dir, _) = files(&[]);
        let fifo = dir.path().join("fifo");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &fifo,
            rustix::fs::FileType::Fifo,
            Mode::RUSR | Mode::WUSR,
            0,
        )
        .unwrap();
        let large = dir.path().join("large.toml");
        let size = usize::try_from(MAX_POLICY_FILE_BYTES).unwrap() + 1;
        fs::write(&large, "#".repeat(size)).unwrap();
        let not_text = dir.path().join("binary.toml");
        fs::write(&not_text, [0xff, 0xfe]).unwrap();
        for (path, words) in [
            (dir.path().join("missing.toml"), "cannot be read"),
            (dir.path().to_path_buf(), "is not a regular file"),
            (fifo, "is not a regular file"),
            (large, "is too large"),
            (not_text, "is not UTF-8"),
        ] {
            let (code, out, err) = check(&[path.to_str().unwrap().to_string()]);
            assert_eq!((code, out.as_str()), (1, ""), "{path:?}");
            assert!(err.contains(words), "{err}");
        }
    }

    #[test]
    fn text_from_a_file_cannot_send_control_characters_to_the_terminal() {
        let (dir, _) = files(&[]);
        let path = dir.path().join("\u{1b}]0;x\u{7}.toml");
        fs::write(&path, "\"a\u{202e}b\" = 1 \u{1b}[2J\n").unwrap();
        let (code, _, err) = check(&[path.to_str().unwrap().to_string()]);
        assert_eq!(code, 1);
        assert!(!err.contains(['\u{1b}', '\u{7}', '\u{202e}']), "{err:?}");
    }

    #[test]
    fn no_file_is_a_usage_error_with_exit_2() {
        let (code, out, err) = check(&[]);
        assert_eq!((code, out.as_str()), (2, ""));
        assert!(err.contains("policy check <file>..."), "{err}");
    }

    #[test]
    fn what_check_calls_good_the_agent_loads() {
        // The same files, placed where the Agent reads them: good means the full policy, and a
        // faulty or contradictory set means the PIN-only state.
        for (texts, good) in [
            (
                vec!["[pin]\nmin_length = 8\n", "[pin]\nhistory = 3\n"],
                true,
            ),
            (
                vec!["[pin]\nmin_length = 8\n", "[pin]\nmin_lenght = 3\n"],
                false,
            ),
            (
                vec!["[pin]\nmin_length = 12\n", "[pin]\nmax_length = 8\n"],
                false,
            ),
        ] {
            let (dir, names) = files(&texts);
            let owner = fs::metadata(dir.path()).unwrap().uid();
            // The loader examines the parent too, so the files lie one level down.
            let admin = dir.path().join("policy.d");
            fs::create_dir(&admin).unwrap();
            fs::set_permissions(&admin, fs::Permissions::from_mode(0o755)).unwrap();
            for name in &names {
                let name = Path::new(name);
                fs::copy(name, admin.join(name.file_name().unwrap())).unwrap();
            }
            let loaded = linuxhello_agent::policy::load(&admin, Path::new("/nonexistent"), owner);
            assert_eq!(check(&names).0 == 0, good, "{texts:?}");
            assert_eq!(matches!(loaded, Policy::Effective(_)), good, "{texts:?}");
        }
    }
}
