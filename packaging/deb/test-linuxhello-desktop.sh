#!/usr/bin/env bash
# Tests of the preinst and postinst of the package linuxhello-desktop: what the installation asks and what it turns on.
# debconf and the commands it calls are stand-ins, so it runs as any user and changes nothing.
#
#   packaging/deb/test-linuxhello-desktop.sh
# shellcheck disable=SC2016 # the checks are strings run by eval
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)/linuxhello-desktop"
dir="$(mktemp -d)"; trap 'rm -rf "$dir"' EXIT
mkdir "$dir/bin" "$dir/run"
export LH_RUN="$dir/run" LH_DEBCONF="$dir/confmodule" LH_CHROME="$dir/chrome" T="$dir" PATH="$dir/bin:$PATH"
# debconf: the answers are in files, and what was asked and shown beforehand is written down.
cat > "$dir/confmodule" <<'SH'
db_subst() { :; }
db_set() { echo "set ${1#*/} $2" >> "$T/did"; printf '%s' "$2" > "$T/answer-${1#*/}.now"; }
db_input() { echo "asked ${2#*/}" >> "$T/did"; }
db_go() { :; }
db_get() { RET=$(cat "$T/answer-${1#*/}"); }
db_stop() { :; }
SH
for command in linuxhello-pam linuxhello-chrome linuxhello-face dpkg-trigger; do
  cat > "$dir/bin/$command" <<'SH'
#!/bin/sh
name=$(basename "$0")
if [ "$1" = status ]; then cat "$T/status-$name"; else echo "$name $*" >> "$T/did"; fi
SH
  chmod 755 "$dir/bin/$command"
done
printf 'sudo    enabled\nlogin   disabled\n' > "$dir/status-linuxhello-pam"
echo "Chrome may save new passkeys itself" > "$dir/status-linuxhello-chrome"
pass=0; fail=0
check() { if eval "$2" >/dev/null 2>&1; then pass=$((pass + 1)); echo "ok   $1"; else fail=$((fail + 1)); echo "FAIL $1: $2"; sed 's/^/     /' "$dir/did"; fi; }
did() { grep -qF -- "$1" "$dir/did"; }
# answers <places> <Chrome: true or false>
answers() { printf '%s' "$1" > "$dir/answer-use-for"; printf '%s' "$2" > "$dir/answer-chrome-passkeys"; }
postinst() { : > "$dir/did"; sh "$here/postinst" "$@" > "$dir/said" 2>&1; }

answers sudo false
sh "$here/preinst" install; postinst configure ""
check "the first installation asks and turns on what was chosen" 'did "asked use-for" && did "linuxhello-pam enable sudo"'
check "and leaves no note behind" '[ -z "$(ls "$dir/run")" ]'
check "without Chrome nothing is asked about it" '! did chrome'
postinst configure 0.0.0+git20271231000000.abcdef0-1
check "an upgrade asks nothing and turns nothing on or off" '! did asked && ! did linuxhello-pam && ! did linuxhello-chrome'
sh "$here/preinst" upgrade 0.0.0+git20271231000000.abcdef0-1; postinst configure 0.0.0+git20271231000000.abcdef0-1
check "also when the preinst was told of the upgrade" '! did asked'
sh "$here/preinst" install 0.0.0+git20271231000000.abcdef0-1; postinst configure 0.0.0+git20271231000000.abcdef0-1
check "an installation after a removal asks again" 'did "asked use-for" && did "linuxhello-pam enable sudo"'

mkdir "$dir/chrome"
postinst configure ""
check "with Chrome it asks, and a no changes nothing" 'did "asked chrome-passkeys" && ! did "linuxhello-chrome"'
answers sudo true; postinst configure ""
check "a yes leaves new passkeys to Linux Hello" 'did "linuxhello-chrome enable"'
answers sudo false; echo "Chrome does not save new passkeys: they are left to Linux Hello" > "$dir/status-linuxhello-chrome"
DEBCONF_RECONFIGURE=1 postinst configure 0.0.0+git20271231000000.abcdef0-1
check "asked again, it shows what is set now, and a no takes it back" 'did "set chrome-passkeys true" && did "linuxhello-chrome disable"'
check "the question says no unless somebody chooses yes" 'awk "/^Template: linuxhello-desktop\/chrome-passkeys/ { t = 1 } t && /^Default:/ { print; exit }" "$here/templates" | grep -qx "Default: false"'

echo "$pass passed, $fail failed"
[[ $fail -eq 0 ]]
