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

/// Whom a command is for, which is also the heading it stands under in the help.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum For {
    /// Everybody, for their own account.
    Yourself,
    /// The administrator: the command reads or changes files that only root and the Agent can open.
    Administrator,
}

impl For {
    /// The heading in the help.
    fn heading(self) -> &'static str {
        match self {
            For::Yourself => "For your own account:",
            For::Administrator => "For the administrator, with sudo:",
        }
    }
}

/// One way to call the program, as the help shows it.
struct Command {
    /// Whom it is for.
    whom: For,
    /// The words after the program's name; the first one is the command.
    words: &'static str,
    /// What it does, in one line.
    does: &'static str,
}

/// Every way to call the program, in the order of the help.
const COMMANDS: &[Command] = &[
    Command {
        whom: For::Yourself,
        words: "status",
        does: "say whether Linux Hello is running and what needs your attention",
    },
    Command {
        whom: For::Yourself,
        words: "pin set",
        does: "set your first PIN",
    },
    Command {
        whom: For::Yourself,
        words: "pin change",
        does: "change your PIN",
    },
    Command {
        whom: For::Yourself,
        words: "passkey-file",
        does: "set up your file of passkeys that work on several computers",
    },
    Command {
        whom: For::Yourself,
        words: "notify [--stay]",
        does: "show what needs attention on the desktop; Plasma starts this when you sign in",
    },
    Command {
        whom: For::Administrator,
        words: "doctor",
        does: "check the whole installation and say how to fix what is wrong",
    },
    Command {
        whom: For::Administrator,
        words: "doctor --before-firmware-update",
        does: "name the PINs and passkeys that a firmware update can take away",
    },
    Command {
        whom: For::Administrator,
        words: "status --user <name|uid>",
        does: "say what needs attention for one account, also when Linux Hello is not running",
    },
    Command {
        whom: For::Administrator,
        words: "policy show --user <name|uid>",
        does: "print the settings an account has chosen for itself",
    },
    Command {
        whom: For::Administrator,
        words: "policy reset --user <name|uid>",
        does: "remove those settings, so that the computer's own apply",
    },
    Command {
        whom: For::Administrator,
        words: "purge --user <name|uid>",
        does: "remove the PIN, passkeys and settings of an account for good",
    },
];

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
    COMMANDS
        .iter()
        .any(|c| c.words.split(' ').next() == Some(word))
}

/// Prints the help: what the program is for, then every command under the heading of whom it is for.
fn print(out: &mut dyn Write) {
    let _ = writeln!(
        out,
        "linuxhello-ctl {}: look after Linux Hello, which signs you in with a PIN, a finger or your face.",
        env!("CARGO_PKG_VERSION")
    );
    let width = COMMANDS.iter().map(|c| c.words.len()).max().unwrap_or(0);
    for whom in [For::Yourself, For::Administrator] {
        let _ = writeln!(out, "\n{}", whom.heading());
        for command in COMMANDS.iter().filter(|c| c.whom == whom) {
            let _ = writeln!(
                out,
                "  linuxhello-ctl {:width$}  {}",
                command.words, command.does
            );
        }
    }
}

#[cfg(test)]
mod tests;
