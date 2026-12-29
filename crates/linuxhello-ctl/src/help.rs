//! What the program is for and which commands it has: `help`, and the answer to a command it does
//! not know.
//!
//! The commands are one table, [`COMMANDS`]. The program looks the first word up there before it
//! runs anything, so a command that the help does not list does not work either
//! (`an_unknown_command_is_named_and_points_to_help_with_exit_2`). What follows the first word is
//! the business of the command itself, which prints its own usage line
//! (`a_known_command_is_left_to_its_own_code`).
//!
//! C4 component: `cliCommands` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

use std::io::Write;

/// The commands that stand under one heading of the help: the heading, which says whom they are for,
/// then for each way to call the program the words after its name (the first one is the command) and
/// what it does, in one line.
type Section = (&'static str, &'static [(&'static str, &'static str)]);

/// Every way to call the program, in the order of the help: first what everybody runs for their own
/// account, then what an administrator runs without root, then what reads or changes files that only
/// root and the Agent can open.
const COMMANDS: [Section; 3] = [
    (
        "For your own account:",
        &[
            (
                "status [--json]",
                "say whether Linux Hello is running and what needs your attention",
            ),
            ("pin set", "set your first PIN"),
            ("pin change", "change your PIN"),
            (
                "policy effective [--json]",
                "print the rules that hold for you, and which of them an administrator set",
            ),
            (
                "passkey-file",
                "set up your file of passkeys that work on several computers",
            ),
            (
                "notify [--stay]",
                "show what needs attention on the desktop; Plasma starts this when you sign in",
            ),
        ],
    ),
    (
        "For the administrator, without sudo:",
        &[(
            "policy check <file>...",
            "say whether policy files are good, before you place them",
        )],
    ),
    (
        "For the administrator, with sudo:",
        &[
            (
                "doctor [--json]",
                "check the whole installation and say how to fix what is wrong",
            ),
            (
                "doctor --before-firmware-update",
                "name the PINs and passkeys that a firmware update can take away",
            ),
            (
                "status --user <name|uid> [--json]",
                "say what needs attention for one account, also when Linux Hello is not running",
            ),
            (
                "policy effective --user <name|uid> [--json]",
                "print the rules that hold for one account",
            ),
            (
                "policy show --user <name|uid>",
                "print the settings an account has chosen for itself",
            ),
            (
                "policy reset --user <name|uid>",
                "remove those settings, so that the computer's own apply",
            ),
            (
                "purge --user <name|uid>",
                "remove the PIN, passkeys and settings of an account for good",
            ),
        ],
    ),
];

/// Every way to call the program, without the headings.
fn commands() -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    COMMANDS.iter().flat_map(|(_, commands)| *commands)
}

/// Answers `args` (the words after the program name) when they ask for help or name no command
/// there is, and returns the exit code: 0 for the help, 2 for an unknown command. `None` means that
/// the first word is a command, which its own code runs.
pub fn answer(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> Option<u8> {
    match args.first().map(String::as_str) {
        None | Some("help" | "--help" | "-h") => {
            print(out);
            Some(0)
        }
        Some(word) if knows(word) => None,
        Some(word) => {
            // `{word:?}` writes control characters as escapes.
            let _ = writeln!(
                err,
                "linuxhello-ctl does not know the command {word:?}.\nRun `linuxhello-ctl help` to see every command."
            );
            Some(2)
        }
    }
}

/// Whether `word` is the first word of a command in the table.
fn knows(word: &str) -> bool {
    commands().any(|(words, _)| words.split(' ').next() == Some(word))
}

/// Prints the help: what the program is for, then every command under the heading of whom it is for.
fn print(out: &mut dyn Write) {
    let _ = writeln!(
        out,
        "linuxhello-ctl {}: look after Linux Hello, which signs you in with a PIN, a finger or your face.",
        env!("CARGO_PKG_VERSION")
    );
    let width = commands().map(|(words, _)| words.len()).max().unwrap_or(0);
    for (heading, commands) in COMMANDS {
        let _ = writeln!(out, "\n{heading}");
        for (words, does) in commands {
            let _ = writeln!(out, "  linuxhello-ctl {words:width$}  {does}");
        }
    }
}

#[cfg(test)]
mod tests;
