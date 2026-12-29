use super::*;

/// Runs [`answer`] and returns its code, what went to standard output and what went to standard error.
fn ask(words: &[&str]) -> (Option<u8>, String, String) {
    let args: Vec<String> = words.iter().map(ToString::to_string).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = answer(&args, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

#[test]
fn no_arguments_help_and_its_flags_print_every_command() {
    for words in [&[][..], &["help"], &["--help"], &["-h"], &["help", "pin"]] {
        let (code, out, err) = ask(words);
        assert_eq!((code, err.as_str()), (Some(0), ""), "{words:?}");
        for command in [
            "status [--json]",
            "status --user <name|uid> [--json]",
            "pin set",
            "pin change",
            "passkey-file",
            "notify [--stay]",
            "doctor [--json]",
            "doctor --before-firmware-update",
            "policy effective [--json]",
            "policy effective --user <name|uid> [--json]",
            "policy check <file>...",
            "policy show --user <name|uid>",
            "policy reset --user <name|uid>",
            "purge --user <name|uid>",
        ] {
            assert!(
                out.lines().any(|l| l
                    .trim_start()
                    .starts_with(&format!("linuxhello-ctl {command}  "))),
                "{command} in {out}"
            );
        }
    }
}

#[test]
fn every_command_has_a_line_of_explanation() {
    let (_, out, _) = ask(&[]);
    for (words, does) in commands() {
        assert!(does.len() > 10, "{words}");
        assert!(!does.contains('\n'), "{words}");
        assert_eq!(out.matches(does).count(), 1, "{words}");
    }
}

#[test]
fn an_unknown_command_is_named_and_points_to_help_with_exit_2() {
    // A flag alone and the second word of a command are no commands either.
    for word in ["stats", "--user", "set", ""] {
        let (code, out, err) = ask(&[word, "x"]);
        assert_eq!((code, out.as_str()), (Some(2), ""));
        assert!(err.contains(&format!("the command \"{word}\"")), "{err}");
        assert!(err.contains("linuxhello-ctl help"), "{err}");
    }
}

#[test]
fn a_known_command_is_left_to_its_own_code() {
    for word in [
        "status",
        "doctor",
        "pin",
        "passkey-file",
        "notify",
        "policy",
        "purge",
    ] {
        assert_eq!(
            ask(&[word, "nonsense"]),
            (None, String::new(), String::new())
        );
    }
}

#[test]
fn an_unknown_word_cannot_send_control_characters_to_the_terminal() {
    let (_, _, err) = ask(&["\u{1b}]0;x\u{7}\u{202e}"]);
    assert!(!err.contains(['\u{1b}', '\u{7}', '\u{202e}']), "{err:?}");
}
