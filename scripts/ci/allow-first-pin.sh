#!/usr/bin/env bash
# For a TEST machine only: lets polkit say yes to a first PIN without the account password, which nobody can type in a
# test that runs over SSH (P-104). A machine that people use must never have this rule: any program of a person could
# then choose their PIN. With "remove" it is taken away again. Needs root through sudo.
set -euo pipefail
rule=/etc/polkit-1/rules.d/00-linuxhello-TEST-ONLY.rules
if [[ "${1:-}" == remove ]]; then sudo rm -f "$rule"; exit 0; fi
sudo tee "$rule" >/dev/null <<'RULE'
// Test machines only, written by scripts/ci/allow-first-pin.sh of linux-hello.
polkit.addRule(function(action, subject) {
    if (action.id == "io.github.LinuxHello.set-first-pin") return polkit.Result.YES;
});
RULE
sudo chmod 644 "$rule"
