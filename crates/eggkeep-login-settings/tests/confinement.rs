//! What the walls around the service allow, read from `security/`: the two polkit rules are run in `node` against a
//! stand-in for polkit, and the AppArmor profile goes through the real parser; each is left out with a word where the
//! program is not installed.

use std::path::Path;
use std::process::Command;

/// The directory `security/` of the repository.
const SECURITY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../security");

fn read(relative: &str) -> String {
    std::fs::read_to_string(Path::new(SECURITY).join(relative))
        .unwrap_or_else(|e| panic!("{relative}: {e}"))
}

#[test]
fn the_rule_lets_only_the_service_start_only_the_two_units() {
    let script = format!(
        r#"
        const load = (path) => {{
          let rule;
          const polkit = {{ Result: {{ YES: "yes" }}, addRule: (f) => {{ rule = f; }} }};
          eval(require("fs").readFileSync({SECURITY:?} + "/polkit/" + path, "utf8"));
          return rule;
        }};
        const strict = load("53-eggkeep-login.rules"), old = load("ubuntu-24.04/53-eggkeep-login.rules");
        const me = {{ user: "eggkeep-login", system_unit: "eggkeep-login-settings.service", no_new_privileges: true }};
        const on24 = {{ user: "eggkeep-login", system_unit: null }};
        const act = (unit, verb, id) => ({{
          id: id || "org.freedesktop.systemd1.manage-units",
          lookup: (key) => ({{ unit: unit, verb: verb }})[key],
        }});
        const on = "eggkeep-login-screen-on.service", off = "eggkeep-login-screen-off.service";
        const want = (rule, action, subject, answer) => {{
          const got = rule(action, subject) ?? "none";
          if (got !== answer) {{
            console.log(action.lookup("unit") + " " + action.lookup("verb") + " " + JSON.stringify(subject) + ": " + got);
            process.exitCode = 1;
          }}
        }};
        for (const [rule, subject] of [[strict, me], [old, on24], [old, me]]) {{
          want(rule, act(on, "start"), subject, "yes");
          want(rule, act(off, "start"), subject, "yes");
          for (const unit of ["sddm.service", "eggkeep-agent.service", on + "\n", "x" + on, undefined])
            want(rule, act(unit, "start"), subject, "none");
          for (const verb of ["stop", "restart", "enable", undefined]) want(rule, act(on, verb), subject, "none");
          want(rule, act(on, "start", "org.freedesktop.systemd1.manage-unit-files"), subject, "none");
          want(rule, act(on, "start"), {{ ...subject, user: "anna" }}, "none");
        }}
        want(strict, act(on, "start"), {{ ...me, system_unit: "eggkeep-ctap.service" }}, "none");
        want(strict, act(on, "start"), {{ ...me, no_new_privileges: false }}, "none");
        want(strict, act(on, "start"), on24, "none");
        want(old, act(on, "start"), {{ ...me, system_unit: "eggkeep-ctap.service" }}, "none");
        "#
    );
    let Ok(out) = Command::new("node").args(["-e", &script]).output() else {
        eprintln!("SKIPPED: node is not installed, so the rules were not run");
        return;
    };
    let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
}

#[test]
fn a_change_needs_an_administrator_at_the_computer() {
    let policy = read("polkit/io.github.Eggkeep.login-screen.policy");
    let action = eggkeep_login_settings::api::CHANGE_ACTION;
    assert!(policy.contains(&format!("<action id=\"{action}\">")));
    for rule in [
        "<allow_any>no<",
        "<allow_inactive>no<",
        "<allow_active>auth_admin_keep<",
        ">unix-user:eggkeep-login<",
    ] {
        assert!(policy.contains(rule), "{rule}");
    }
}

#[test]
fn the_service_runs_no_program_and_has_no_rights() {
    let profile = read("apparmor/eggkeep-login-settings");
    let rules: Vec<&str> = profile
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .collect();
    for rule in &rules {
        let run =
            rule.starts_with('/') && rule.split(' ').next_back().is_some_and(|m| m.contains('x'));
        assert!(!run, "the profile lets it run something: {rule}");
    }
    assert!(rules.contains(&"deny capability,"));
    let unit = read("systemd/eggkeep-login-settings.service");
    for line in [
        "User=eggkeep-login",
        "NoNewPrivileges=yes",
        "ProtectHome=yes",
        "ProtectSystem=strict",
        "CapabilityBoundingSet=",
        "AppArmorProfile=eggkeep-login-settings",
    ] {
        assert!(unit.lines().any(|l| l == line), "{line}");
    }
}

#[test]
fn the_login_screen_may_read_the_wallpaper_and_only_the_service_may_write_it() {
    let unit = read("systemd/eggkeep-login-settings.service");
    for line in [
        "UMask=0022",
        "StateDirectoryMode=0755",
        "StateDirectory=eggkeep-login-screen",
    ] {
        assert!(unit.lines().any(|l| l == line), "{line}");
    }
}

#[test]
fn the_two_steps_take_no_input() {
    for unit in ["on", "off"] {
        let text = read(&format!("systemd/eggkeep-login-screen-{unit}.service"));
        for line in text
            .lines()
            .filter(|l| l.starts_with("Exec") || l.starts_with("Environment"))
        {
            assert!(
                line.starts_with("ExecStart=/usr/sbin/eggkeep-") && !line.contains(['%', '$']),
                "{line}"
            );
        }
    }
}

#[test]
fn the_profile_is_one_that_apparmor_takes() {
    let path = Path::new(SECURITY).join("apparmor/eggkeep-login-settings");
    let Ok(out) = Command::new("apparmor_parser")
        .args(["-Q", "-K"])
        .arg(path)
        .output()
    else {
        eprintln!("SKIPPED: apparmor_parser is not installed");
        return;
    };
    let said = String::from_utf8_lossy(&out.stderr);
    // An older AppArmor does not know abi 4.0.
    assert!(out.status.success() || said.contains("abi"), "{said}");
}
