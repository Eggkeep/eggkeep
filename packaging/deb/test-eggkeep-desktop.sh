#!/usr/bin/env bash
# Tests of the preinst and postinst of the package eggkeep-desktop: what the installation asks and what it turns on.
# debconf and the commands it calls are stand-ins, so it runs as any user and changes nothing.
#
#   packaging/deb/test-eggkeep-desktop.sh
# shellcheck disable=SC2016 # the checks are strings run by eval
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)/eggkeep-desktop"
dir="$(mktemp -d)"; trap 'rm -rf "$dir"' EXIT
mkdir "$dir/bin" "$dir/run"
export EK_RUN="$dir/run" EK_DISPLAY_MANAGER="$dir/display-manager.service" EK_DEBCONF="$dir/confmodule" EK_CHROME="$dir/chrome" T="$dir" PATH="$dir/bin:$PATH"
# debconf: the answers are in files, and what was asked and shown beforehand is written down.
cat > "$dir/confmodule" <<'SH'
db_subst() { :; }
db_set() { echo "set ${1#*/} $2" >> "$T/did"; printf '%s' "$2" > "$T/answer-${1#*/}.now"; }
# $T/nobody: there is no person, so debconf shows nothing and says so with 30.
db_input() { [ ! -e "$T/nobody" ] || return 30; echo "asked ${2#*/}" >> "$T/did"; }
db_fget() { RET=false; [ ! -e "$T/preseeded" ] || RET=true; }
db_go() { :; }
db_get() { RET=$(cat "$T/answer-${1#*/}"); }
db_stop() { :; }
SH
for command in eggkeep-pam eggkeep-chrome eggkeep-face dpkg-trigger; do
  cat > "$dir/bin/$command" <<'SH'
#!/bin/sh
name=$(basename "$0")
if [ "$1" = status ]; then cat "$T/status-$name"; else echo "$name $*" >> "$T/did"; fi
SH
  chmod 755 "$dir/bin/$command"
done
printf 'sudo    enabled\nlogin   disabled\n' > "$dir/status-eggkeep-pam"
echo "Chrome may save new passkeys itself" > "$dir/status-eggkeep-chrome"
pass=0; fail=0
check() { if eval "$2" >/dev/null 2>&1; then pass=$((pass + 1)); echo "ok   $1"; else fail=$((fail + 1)); echo "FAIL $1: $2"; sed 's/^/     /' "$dir/did"; fi; }
did() { grep -qF -- "$1" "$dir/did"; }
# answers <places> <Chrome: true or false>
answers() { printf '%s' "$1" > "$dir/answer-use-for"; printf '%s' "$2" > "$dir/answer-chrome-passkeys"; }
postinst() { : > "$dir/did"; sh "$here/postinst" "$@" > "$dir/said" 2>&1; }

answers sudo false
sh "$here/preinst" install; postinst configure ""
check "the first installation asks and turns on what was chosen" 'did "asked use-for" && did "eggkeep-pam enable sudo"'
check "and leaves no note behind" '[ -z "$(ls "$dir/run")" ]'
check "without Chrome nothing is asked about it" '! did chrome'
postinst configure 0.0.0+git20271231000000.abcdef0-1
check "an upgrade asks nothing and turns nothing on or off" '! did asked && ! did eggkeep-pam && ! did eggkeep-chrome'
sh "$here/preinst" upgrade 0.0.0+git20271231000000.abcdef0-1; postinst configure 0.0.0+git20271231000000.abcdef0-1
check "also when the preinst was told of the upgrade" '! did asked'
sh "$here/preinst" install 0.0.0+git20271231000000.abcdef0-1; postinst configure 0.0.0+git20271231000000.abcdef0-1
check "an installation after a removal asks again" 'did "asked use-for" && did "eggkeep-pam enable sudo"'

mkdir "$dir/chrome"
postinst configure ""
check "with Chrome it asks, and a no changes nothing" 'did "asked chrome-passkeys" && ! did "eggkeep-chrome"'
answers sudo true; postinst configure ""
check "a yes leaves new passkeys to Eggkeep" 'did "eggkeep-chrome enable"'
answers sudo false; echo "Chrome does not save new passkeys: they are left to Eggkeep" > "$dir/status-eggkeep-chrome"
DEBCONF_RECONFIGURE=1 postinst configure 0.0.0+git20271231000000.abcdef0-1
check "asked again, it shows what is set now, and a no takes it back" 'did "set chrome-passkeys true" && did "eggkeep-chrome disable"'
check "the question says no unless somebody chooses yes" 'awk "/^Template: eggkeep-desktop\/chrome-passkeys/ { t = 1 } t && /^Default:/ { print; exit }" "$here/templates" | grep -qx "Default: false"'

# Eggkeep's own login screen (#790). The switch comes with the trigger, when every package is set up.
rm -rf "$dir/chrome"; ln -s /usr/lib/systemd/system/sddm.service "$dir/display-manager.service"
own() { printf '%s' "$1" > "$dir/answer-own-login-screen"; }
trigger() { : > "$dir/did"; sh "$here/postinst" triggered eggkeep-next-step > "$dir/said" 2>&1; }
own true; postinst configure ""
check "without the package of the login screen nothing is asked about it" '! did own-login-screen'
cp "$dir/bin/eggkeep-face" "$dir/bin/eggkeep-greetd"
printf 'disabled\nthe login screen of this computer: sddm\n' > "$dir/status-eggkeep-greetd"
postinst configure ""
check "with it the installation offers it, and switches nothing yet" 'did "asked own-login-screen" && ! did eggkeep-greetd'
trigger
check "after a yes the login screen is switched when everything is set up" 'did "eggkeep-pam enable login" && did "eggkeep-greetd switch"'
check "and the person is told how to go back" 'grep -q "sudo eggkeep-greetd disable" "$dir/said"'
trigger
check "a later trigger switches nothing again" '! did eggkeep-greetd'
own false; postinst configure ""; trigger
check "after a no the login screen stays" '! did eggkeep-greetd && ! did "enable login"'
check "and no note is left behind" '[ -z "$(ls "$dir/run")" ]'
own true; touch "$dir/nobody"; postinst configure ""; trigger
check "an installation without a person never switches the login screen" '! did eggkeep-greetd && ! did "enable login"'
touch "$dir/preseeded"; postinst configure ""; trigger
check "unless an administrator gave the answer beforehand" 'did "eggkeep-greetd switch"'
rm "$dir/nobody" "$dir/preseeded"; own true; postinst configure 0.0.0+git20271231000000.abcdef0-1; trigger
check "an upgrade neither asks nor switches" '! did own-login-screen && ! did eggkeep-greetd'
rm "$dir/display-manager.service"; postinst configure ""
check "a computer without a login screen is not asked" '! did own-login-screen'
ln -s /usr/lib/systemd/system/greetd.service "$dir/display-manager.service"
printf 'enabled\nthe login screen of this computer: greetd\n' > "$dir/status-eggkeep-greetd"
own false; DEBCONF_RECONFIGURE=1 postinst configure 0.0.0+git20271231000000.abcdef0-1
check "asked again, it shows what is used now, and a no brings the old one back" 'did "set own-login-screen true" && did "eggkeep-greetd disable"'
own true; DEBCONF_RECONFIGURE=1 postinst configure 0.0.0+git20271231000000.abcdef0-1
check "asked again, a yes switches at once" 'did "eggkeep-greetd switch"'
printf '#!/bin/sh\n[ "$1" != enable ]\n' > "$dir/bin/eggkeep-pam"; own true; postinst configure ""; trigger
check "where Eggkeep cannot be turned on for it, the login screen stays" '! did "eggkeep-greetd switch"'
check "the question recommends it" 'awk "/^Template: eggkeep-desktop\/own-login-screen/ { t = 1 } t && /^Default:/ { print; exit }" "$here/templates" | grep -qx "Default: true"'
: > "$dir/did"; printf '#!/bin/sh\necho "eggkeep-pam $*" >> "$T/did"\n' > "$dir/bin/eggkeep-pam"; sh "$here/prerm" remove
check "the removal brings the old login screen back" 'did "eggkeep-greetd disable" && did "eggkeep-pam disable login"'

echo "$pass passed, $fail failed"
[[ $fail -eq 0 ]]
