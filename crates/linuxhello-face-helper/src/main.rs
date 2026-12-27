//! linuxhello-face-helper: one request of the Agent, started by systemd for each connection. Without
//! an argument it serves `/run/linuxhello-face/face.sock` (`linuxhello-face.socket`,
//! `linuxhello-face@.service`) in the role `check`; with the argument `enrol` it serves
//! `/run/linuxhello-face/enrol.sock` (`linuxhello-face-enrol.socket`,
//! `linuxhello-face-enrol@.service`) in the role `enrol`. The connection is its standard input and
//! output; see the library for the exchange and what it refuses.
//!
//! With the arguments `infrared <device>` it serves nobody: it only says with its exit code whether that
//! camera is an infrared one. `linuxhello-face`, the command that sets the face up, asks it, so that
//! choosing a camera and signing in use the same rule.
//!
//! Like the Agent and the TPM provider, it marks itself not dumpable and refuses to run unless the
//! AppArmor profile of its role enforces it (AGENTS.md invariant 3), before it reads anything:
//! `linuxhello-face-helper` for `check`, `linuxhello-face-enrol` for `enrol`, which alone may write
//! Howdy's face models.
//!
//! C4 container: `faceHelper` ([workspace.dsl](https://github.com/LinuxHello/linux-hello-architecture/blob/main/workspace.dsl))

#![forbid(unsafe_code)]

use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::ExitCode;

use linuxhello_face_helper::{camera_formats, is_infrared, serve, FormatsOf, Howdy, Outcome, Role};

/// The role the unit asks for: its only argument, `enrol`, or none for `check`. Anything else is
/// refused, so a mistyped unit does not serve a role by accident.
fn role_of(arguments: &[String]) -> Option<Role> {
    match arguments {
        [] => Some(Role::Check),
        [word] if word == "enrol" => Some(Role::Enrol),
        _ => None,
    }
}

/// The camera to judge, for the arguments `infrared <device>`; `None` for any others.
fn camera_of(arguments: &[String]) -> Option<&Path> {
    match arguments {
        [word, device] if word == "infrared" => Some(Path::new(device)),
        _ => None,
    }
}

/// What `infrared <device>` answers: 0 when the camera delivers nothing but greyscale, 4 when it counts
/// as infrared but offers other formats too, 1 when it does not count as infrared, 2 when it cannot be
/// asked (`a_camera_is_judged_by_its_formats`). A sign-in accepts 0 and 4; the set-up prefers 0, because
/// a raw entry of a laptop's camera chip offers everything and gives Howdy no picture (#784).
fn judge(device: &Path, formats_of: FormatsOf) -> u8 {
    match formats_of(device) {
        Ok(formats) if is_infrared(&formats) => {
            if formats.iter().all(|format| is_infrared(&[*format])) {
                0
            } else {
                4
            }
        }
        Ok(_) => 1,
        Err(_) => 2,
    }
}

/// The AppArmor profile the helper must run under in `role`.
const fn profile_of(role: Role) -> &'static str {
    match role {
        Role::Check => "linuxhello-face-helper",
        Role::Enrol => "linuxhello-face-enrol",
    }
}

/// Where the kernel gives a process its AppArmor label: the AppArmor file first, which is right
/// when several security modules are stacked, then the older shared one.
const LABEL_FILES: [&str; 2] = [
    "/proc/self/attr/apparmor/current",
    "/proc/self/attr/current",
];

/// Whether `label`, the text of a label file, says that `profile` enforces this process:
/// `<profile> (enforce)`, or a stack of it with `unconfined`. A complain-mode or mixed label,
/// another profile (the other role's included) and `unconfined` alone do not count
/// (`only_the_roles_profile_in_enforce_mode_counts`).
fn enforced(label: &str, profile: &str) -> bool {
    let Some(stack) = label
        .trim_end_matches(['\n', '\0'])
        .strip_suffix(" (enforce)")
    else {
        return false;
    };
    let parts: Vec<&str> = stack.split("//&").collect();
    parts.contains(&profile) && parts.iter().all(|p| *p == profile || *p == "unconfined")
}

/// Makes the process not dumpable and refuses to run unless `profile` enforces it.
///
/// # Errors
///
/// The reason the helper must not run, for the journal.
fn guard(profile: &str) -> Result<(), String> {
    rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable)
        .map_err(|e| format!("cannot mark the process not dumpable: {e}"))?;
    let label = LABEL_FILES.iter().find_map(|path| {
        std::fs::read_to_string(path)
            .ok()
            .filter(|label| !label.trim().is_empty())
    });
    match label {
        Some(label) if enforced(&label, profile) => Ok(()),
        label => Err(format!(
            "refusing to run: the AppArmor profile {profile} does not enforce this process (its label is {:?})",
            label.as_deref().map_or("unknown", |l| l.trim_end_matches(['\n', '\0']))
        )),
    }
}

/// The connection systemd passed as standard input.
///
/// # Errors
///
/// When standard input cannot be taken over.
fn connection() -> Result<UnixStream, String> {
    let fd = std::io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|e| format!("standard input: {e}"))?;
    Ok(UnixStream::from(fd))
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let Some(device) = camera_of(&arguments) {
        return match guard(profile_of(Role::Check)) {
            Ok(()) => ExitCode::from(judge(device, camera_formats)),
            Err(reason) => {
                eprintln!("linuxhello-face-helper: {reason}");
                ExitCode::from(3)
            }
        };
    }
    let Some(role) = role_of(&arguments) else {
        eprintln!("linuxhello-face-helper: refusing to run: unknown arguments {arguments:?}");
        return ExitCode::FAILURE;
    };
    let mut stream = match guard(profile_of(role)).and_then(|()| connection()) {
        Ok(stream) => stream,
        Err(reason) => {
            eprintln!("linuxhello-face-helper: {reason}");
            return ExitCode::FAILURE;
        }
    };
    match serve(&mut stream, &Howdy::installed(), role) {
        Outcome::Answered(code) => {
            eprintln!("linuxhello-face-helper: answered {code}");
            ExitCode::SUCCESS
        }
        Outcome::Refused => {
            eprintln!("linuxhello-face-helper: refused: no request of this role came");
            ExitCode::FAILURE
        }
        Outcome::AgentLeft => {
            eprintln!("linuxhello-face-helper: the Agent left; Howdy was ended");
            ExitCode::SUCCESS
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{camera_of, enforced, judge, profile_of, role_of, Role};
    use std::path::Path;

    #[test]
    fn a_camera_is_judged_by_its_formats() {
        let camera = Path::new("/dev/video0");
        assert_eq!(judge(camera, |_| Ok(vec![u32::from_le_bytes(*b"GREY")])), 0);
        assert_eq!(judge(camera, |_| Ok(vec![u32::from_le_bytes(*b"YUYV")])), 1);
        let grey_and_colour = |_: &Path| {
            Ok(vec![
                u32::from_le_bytes(*b"GREY"),
                u32::from_le_bytes(*b"YUYV"),
            ])
        };
        assert_eq!(judge(camera, grey_and_colour), 4);
        assert_eq!(judge(camera, |_| Ok(vec![])), 1);
        assert_eq!(
            judge(camera, |_| Err(std::io::Error::other("not a camera"))),
            2
        );
    }

    #[test]
    fn only_the_word_infrared_and_one_device_ask_about_a_camera() {
        let words = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            camera_of(&words(&["infrared", "/dev/video2"])),
            Some(Path::new("/dev/video2"))
        );
        for other in [&[][..], &["infrared"], &["enrol"], &["infrared", "a", "b"]] {
            assert_eq!(camera_of(&words(other)), None, "{other:?}");
        }
        assert_eq!(role_of(&words(&["infrared", "/dev/video2"])), None);
    }

    #[test]
    fn only_the_roles_profile_in_enforce_mode_counts() {
        let check = profile_of(Role::Check);
        let enrol = profile_of(Role::Enrol);
        assert_eq!(check, "linuxhello-face-helper");
        assert_eq!(enrol, "linuxhello-face-enrol");
        assert!(enforced("linuxhello-face-helper (enforce)\n", check));
        assert!(enforced(
            "linuxhello-face-helper//&unconfined (enforce)\n",
            check
        ));
        assert!(enforced("linuxhello-face-enrol (enforce)\n", enrol));
        for label in [
            "",
            "unconfined",
            "linuxhello-face-helper (complain)\n",
            "linuxhello-agent (enforce)\n",
            "linuxhello-face-enrol (enforce)\n",
            "linuxhello-face-helper//child (enforce)\n",
            "linuxhello-face-helper//&other (enforce)\n",
            "linuxhello-face-helper//&unconfined (mixed)\n",
        ] {
            assert!(!enforced(label, check), "{label:?}");
        }
        assert!(!enforced("linuxhello-face-helper (enforce)\n", enrol));
    }

    #[test]
    fn the_unit_chooses_the_role_and_nothing_else_is_accepted() {
        assert_eq!(role_of(&[]), Some(Role::Check));
        assert_eq!(role_of(&["enrol".to_string()]), Some(Role::Enrol));
        for arguments in [
            vec!["check".to_string()],
            vec!["Enrol".to_string()],
            vec!["enrol".to_string(), "x".to_string()],
            vec![String::new()],
        ] {
            assert_eq!(role_of(&arguments), None, "{arguments:?}");
        }
    }
}
