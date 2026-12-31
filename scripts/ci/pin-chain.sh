#!/usr/bin/env bash
# The whole PIN chain on a real machine: the Agent and the TPM provider installed as packages would
# install them, on a real system bus, under their enforcing AppArmor profiles, with a TPM behind the
# provider. `eggkeep-ctl pin set` and `pin change` run as an ordinary user and must set the PIN,
# refuse a wrong current PIN, and change the key's authorisation in the TPM: after a change only the
# new PIN works. Prints PASS or FAIL per check and exits non-zero if any failed.
#
#   scripts/ci/pin-chain.sh     run in a throwaway VM that has /dev/tpmrm0 (make vm-test-pin in the
#                               workstation repository)
#
# It changes the machine it runs on: it creates users, installs files under /usr, /etc and /var,
# loads AppArmor profiles and starts two units, so it refuses to run anywhere but a throwaway VM
# (EK_CONFINEMENT_INSTALL=yes). The provider is a dynamic binary: build it on the release of the VM.
#
# Needs: the static Agent and CLI (cargo build --release --target x86_64-unknown-linux-musl
# -p eggkeep-agent -p eggkeep-ctl), the provider (cargo build --release -p
# eggkeep-tpm-provider), the libtss2 runtime libraries, sudo, systemd, AppArmor.
set -uo pipefail
cd "$(dirname "$0")/../.."

if [[ "${EK_CONFINEMENT_INSTALL:-}" != yes ]]; then
  echo "refusing to install the Agent and the provider on this machine: this script is for a throwaway VM." >&2
  echo "Set EK_CONFINEMENT_INSTALL=yes only in a VM you can delete." >&2
  exit 2
fi

root=$PWD
sec=$root/security
musl=$root/target/x86_64-unknown-linux-musl/release
agent=$musl/eggkeep-agent
ctl=$musl/eggkeep-ctl
prov=$root/target/release/eggkeep-tpm-provider
for f in "$agent" "$ctl" "$prov" "$sec/dbus/io.github.Eggkeep.Agent1.conf" \
         "$sec/dbus/io.github.Eggkeep.Agent1.service" "$sec/systemd/eggkeep-agent.service" \
         "$sec/systemd/eggkeep-tpm-provider.service" "$sec/systemd/eggkeep.sysusers" \
         "$sec/apparmor/eggkeep-agent" "$sec/apparmor/eggkeep-tpm-provider"; do
  [[ -f "$f" ]] || { echo "$f not found" >&2; exit 2; }
done
[[ -c /dev/tpmrm0 ]] || { echo "no /dev/tpmrm0 on this machine" >&2; exit 2; }

id lh >/dev/null 2>&1 || sudo useradd --create-home --shell /usr/sbin/nologin lh
set +e +o pipefail
fail=0
check() { # name, command that succeeds when the property holds; a failure shows what it said
  local out
  if out=$(eval "$2" 2>&1); then echo "PASS $1"; else echo "FAIL $1"; fail=$((fail + 1)); printf '     %s\n' "$(printf '%s' "$out" | head -3)"; fi
}

# A throwaway software TPM: clear its lockout and let it allow many wrong tries, so that repeated runs
# of this script do not lock it (its default is three wrong authorisations for the whole TPM).
sudo tpm2_dictionarylockout --clear-lockout >/dev/null 2>&1
sudo tpm2_dictionarylockout --setup-parameters --max-tries=100 --recovery-time=10 --lockout-recovery-time=10 >/dev/null 2>&1

sudo systemd-sysusers "$sec/systemd/eggkeep.sysusers"
sudo install -D -m755 "$agent" /usr/libexec/eggkeep/eggkeep-agent
sudo install -D -m755 "$prov" /usr/libexec/eggkeep/eggkeep-tpm-provider
sudo install -D -m755 "$ctl" /usr/bin/eggkeep-ctl
sudo install -D -m644 "$sec/dbus/io.github.Eggkeep.Agent1.conf" /usr/share/dbus-1/system.d/io.github.Eggkeep.Agent1.conf
sudo install -D -m644 "$sec/dbus/io.github.Eggkeep.Agent1.service" /usr/share/dbus-1/system-services/io.github.Eggkeep.Agent1.service
sudo install -m644 "$sec/apparmor/eggkeep-agent" /etc/apparmor.d/eggkeep-agent
sudo install -m644 "$sec/apparmor/eggkeep-tpm-provider" /etc/apparmor.d/eggkeep-tpm-provider
sudo install -D -m644 "$sec/polkit/50-eggkeep-agent.rules" /etc/polkit-1/rules.d/50-eggkeep-agent.rules
sudo install -D -m644 "$sec/polkit/io.github.Eggkeep.policy" /usr/share/polkit-1/actions/io.github.Eggkeep.policy
# Nobody is at a screen here to type the account password for a first PIN (P-104).
bash scripts/ci/allow-first-pin.sh
sudo systemctl restart polkit; sleep 1
sudo install -m644 "$sec/systemd/eggkeep-agent.service" /usr/lib/systemd/system/eggkeep-agent.service
sudo install -m644 "$sec/systemd/eggkeep-tpm-provider.service" /usr/lib/systemd/system/eggkeep-tpm-provider.service
sudo apparmor_parser -r /etc/apparmor.d/eggkeep-agent /etc/apparmor.d/eggkeep-tpm-provider
sudo systemctl reload dbus; sudo systemctl daemon-reload
sudo systemctl stop eggkeep-agent eggkeep-tpm-provider 2>/dev/null
sudo systemctl reset-failed eggkeep-agent eggkeep-tpm-provider 2>/dev/null
# The denial check below looks at the log from here on only.
T0=$(date +%s)
# A clean state: no PIN records from an earlier run.
sudo rm -rf /var/lib/eggkeep/users /var/lib/eggkeep/pinlock.toml
# The provider first: the Agent asks it for the TPM's limit when it starts.
sudo systemctl start eggkeep-tpm-provider; sleep 2
sudo systemctl start eggkeep-agent
for _ in 1 2 3 4 5 6 7 8 9 10; do busctl --system list --no-pager 2>/dev/null | grep -q "^io.github.Eggkeep.Agent1 " && break; sleep 1; done

check "both_units_run_confined" '[ "$(systemctl is-active eggkeep-tpm-provider)" = active ] && [ "$(systemctl is-active eggkeep-agent)" = active ] && sudo grep -qx "eggkeep-agent (enforce)" /sys/kernel/security/apparmor/profiles && sudo grep -qx "eggkeep-tpm-provider (enforce)" /sys/kernel/security/apparmor/profiles'

LHUID=$(id -u lh)
# The command reads the PINs from standard input when it is not a terminal: the new PIN, and again.
pin() { # arguments: set|change, then the lines to type
  local cmd=$1; shift
  printf '%s\n' "$@" | sudo -u lh /usr/bin/eggkeep-ctl pin "$cmd" 2>&1
}
RECORD=/var/lib/eggkeep/users/$LHUID/pin-root.toml

check "pin_change_before_a_pin_is_set_is_refused" 'pin change 111111 222222 222222 | grep -q "refused"'
check "pin_set_sets_the_first_pin_in_the_tpm" 'pin set 111111 111111 | grep -q "Done\.$"'
check "the_record_is_private_to_the_agent" '[ "$(sudo stat -c "%U %a" $RECORD)" = "eggkeep 600" ]'
check "the_record_holds_no_pin" '! sudo grep -q 111111 $RECORD'
check "pin_set_twice_is_refused" 'pin set 333333 333333 | grep -q "refused"'
check "two_different_new_pins_change_nothing" 'pin change 111111 222222 222223 | grep -q "not the same"'
check "a_wrong_current_pin_is_refused_by_the_tpm_path" 'pin change 999999 222222 222222 | grep -q "current PIN is wrong"'
check "the_right_current_pin_changes_the_pin" 'pin change 111111 222222 222222 | grep -q "Done\.$"'
check "after_a_change_the_old_pin_no_longer_works" 'pin change 111111 333333 333333 | grep -q "current PIN is wrong"'
check "after_a_change_the_new_pin_works" 'pin change 222222 333333 333333 | grep -q "Done\.$"'
check "a_pin_that_is_too_short_is_not_accepted" 'pin change 333333 1 1 | grep -q "not accepted"'
check "a_pin_without_a_digit_is_not_accepted_by_the_default_policy" 'pin change 333333 abcdefgh abcdefgh | grep -q "not accepted"'
check "the_pin_still_works_after_a_refused_change" 'pin change 333333 444444 444444 | grep -q "Done\.$"'
check "the_current_pin_cannot_be_chosen_as_the_new_pin" 'pin change 444444 444444 444444 | grep -q "not accepted"'
check "no_confinement_denial_in_the_log" '! sudo journalctl -k --no-pager --since "@$T0" 2>/dev/null | grep -E "apparmor=\"DENIED\".*(eggkeep-agent|eggkeep-tpm-provider|eggkeep-ctl)" | head -3 | grep .'

# P-14 on a real machine. The TPM counts wrong tries for every user together and locks all of them at
# its own limit; here it allows three. The Agent reads that limit when it starts and keeps its own at
# half of it (one), so one user's wrong PINs are stopped by the Agent before they reach the TPM and
# leave the other user's PIN working.
id lh2 >/dev/null 2>&1 || sudo useradd --create-home --shell /usr/sbin/nologin lh2
pin_as() { # arguments: user, set|change, then the lines to type
  local user=$1 cmd=$2; shift 2
  printf '%s\n' "$@" | sudo -u "$user" /usr/bin/eggkeep-ctl pin "$cmd" 2>&1
}
sudo tpm2_dictionarylockout --clear-lockout >/dev/null 2>&1
sudo tpm2_dictionarylockout --setup-parameters --max-tries=3 --recovery-time=10 --lockout-recovery-time=10 >/dev/null 2>&1
# The provider reads the TPM's properties once, when it starts, and the Agent asks it when the Agent
# starts: both restart, the provider first, to see the new limit.
sudo systemctl restart eggkeep-tpm-provider; sleep 2
sudo systemctl restart eggkeep-agent
for _ in 1 2 3 4 5 6 7 8 9 10; do busctl --system list --no-pager 2>/dev/null | grep -q "^io.github.Eggkeep.Agent1 " && break; sleep 1; done
check "the_status_says_the_tpm_lowered_the_pin_limit" 'sudo -u lh /usr/bin/eggkeep-ctl status | grep -q tpm-dictionary-limit-low'
check "a_second_user_sets_a_pin" 'pin_as lh2 set 555555 555555 | grep -q "Done\.$"'
check "one_users_wrong_pins_are_stopped_by_the_agent_not_the_tpm" 'pin_as lh change 000000 666666 666666 | grep -q "Too many wrong PINs" && pin_as lh change 000000 666666 666666 | grep -q "Too many wrong PINs" && pin_as lh change 000000 666666 666666 | grep -q "Too many wrong PINs"'
check "the_other_users_pin_still_works_while_the_first_is_locked" 'pin_as lh2 change 555555 777777 777777 | grep -q "Done\.$"'
check "the_tpm_itself_is_not_in_lockout" '! sudo tpm2_getcap properties-variable 2>/dev/null | grep -A1 TPM2_PT_PERMANENT | grep -q "inLockout: *1"'
# Back to a TPM that tolerates repeated runs of this script, and a clean lock.
sudo tpm2_dictionarylockout --clear-lockout >/dev/null 2>&1
sudo tpm2_dictionarylockout --setup-parameters --max-tries=100 --recovery-time=10 --lockout-recovery-time=10 >/dev/null 2>&1
sudo systemctl stop eggkeep-agent; sudo rm -f /var/lib/eggkeep/pinlock.toml
sudo systemctl restart eggkeep-tpm-provider; sleep 2; sudo systemctl start eggkeep-agent

# A cleared TPM: the keys it made are gone (a clear gives it a new seed), and the status says so for
# a user who has a PIN record, without any PIN being tried. This is last, because it ends the keys of
# this run; the next run starts from a clean state.
check "the_status_is_clean_while_the_tpm_holds_the_key" '! sudo -u lh2 /usr/bin/eggkeep-ctl status | grep -q tpm-cleared'
sudo tpm2_clear >/dev/null 2>&1
sudo systemctl restart eggkeep-tpm-provider; sleep 2
check "a_cleared_tpm_is_reported_in_the_status" 'sudo -u lh2 /usr/bin/eggkeep-ctl status | grep -q tpm-cleared'
check "a_user_without_a_record_is_not_told_the_tpm_was_cleared" '! sudo -u nobody /usr/bin/eggkeep-ctl status | grep -q tpm-cleared'

# Leave the machine as the other VM checks expect it: no provider, no PIN records, and a TPM that
# allows many tries (a clear resets the limit to the TPM's own default of three).
sudo tpm2_dictionarylockout --clear-lockout >/dev/null 2>&1
sudo tpm2_dictionarylockout --setup-parameters --max-tries=100 --recovery-time=10 --lockout-recovery-time=10 >/dev/null 2>&1
sudo systemctl stop eggkeep-agent eggkeep-tpm-provider
sudo rm -rf /var/lib/eggkeep/users /var/lib/eggkeep/pinlock.toml

echo
if [[ $fail -eq 0 ]]; then echo "All checks passed."; else echo "$fail check(s) failed."; exit 1; fi
