#!/usr/bin/env bash
# Tests of linuxhello-pam, the command of the package libpam-linuxhello that adds Linux Hello to,
# and removes it from, PAM files. Runs on copies of Ubuntu's files in a temporary directory, as
# any user (LH_PAM_ETC, LH_PAM_VENDOR, LH_XDG and LINUXHELLO_SHARE point the command there). Needs bash and awk.
#
#   packaging/deb/test-linuxhello-pam.sh
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
dir="$(mktemp -d)"; trap 'rm -rf "$dir"' EXIT
root="$here/../.."
mkdir "$dir/share" "$dir/vendor" "$dir/xdg"
cp "$root"/scripts/prototype/{pam-insert.awk,lock-screen-pam.sh} "$root"/crates/pam-linuxhello/pam.d/kde-{unavailable,sensors} "$dir/share/"
export LH_PAM_ETC="$dir" LH_PAM_VENDOR="$dir/vendor" LH_XDG="$dir/xdg" LINUXHELLO_SHARE="$dir/share" LH_PAM_ETC_TEST=yes
export LH_SDDM_THEMES="$dir/themes" LH_SDDM_ETC="$dir/sddm.conf.d" LH_SDDM_VENDOR="$dir/sddm.vendor" LH_SDDM_GREETER="$dir/greeter-qt6"
export LH_POLKIT_HELPER_UNIT="$dir/polkit-helper.service"
cmd="$here/linuxhello-pam"
pass=0; fail=0
ok() { pass=$((pass + 1)); echo "ok   $1"; }
bad() { fail=$((fail + 1)); echo "FAIL $1: $2"; }
check() { if eval "$2"; then ok "$1"; else bad "$1" "$2"; fi; }
count() { grep -c 'pam_linuxhello.so' "$1"; }
line_of() { awk -v t="$2" 'index($0, t) { print NR; exit }' "$1"; }

reset() {
  cat > "$dir/login" <<'PAM'
#%PAM-1.0
auth       optional   pam_faildelay.so  delay=3000000
auth       requisite  pam_nologin.so
@include common-auth
session    required   pam_limits.so
PAM
  cat > "$dir/sudo" <<'PAM'
#%PAM-1.0
session    required   pam_limits.so
@include common-auth
@include common-account
PAM
  sed 's/pam_limits/pam_env/' "$dir/sudo" > "$dir/sudo-i"
  cat > "$dir/sddm" <<'PAM'
#%PAM-1.0
auth    requisite       pam_nologin.so
auth    required        pam_succeed_if.so user != root quiet_success
@include common-auth
-auth   optional        pam_kwallet5.so
@include common-account
PAM
  rm -f "$dir"/*.linuxhello-orig "$dir/kde"
}

reset
"$cmd" enable sudo login >/dev/null
check "enable puts the line directly before common-auth in login" '[ "$(line_of "$dir/login" pam_linuxhello.so)" = 4 ] && [ "$(line_of "$dir/login" common-auth)" = 5 ]'
check "enable gives sudo the sudo context" 'grep -q "pam_linuxhello.so context=sudo # linux-hello$" "$dir/sudo"'
check "enable gives sudo -i the same" 'grep -q "pam_linuxhello.so context=sudo # linux-hello$" "$dir/sudo-i" && grep -q pam_env "$dir/sudo-i"'
check "enable keeps the original next to the file" 'cmp -s "$dir/login.linuxhello-orig" <(sed "/pam_linuxhello/d" "$dir/login")'
check "the line lets the password work when Linux Hello fails or is missing" 'grep -q "authinfo_unavail=ignore module_unknown=ignore" "$dir/login"'
"$cmd" enable login >/dev/null
check "enable twice leaves one line" '[ "$(count "$dir/login")" = 1 ]'

reset
check "enable says in plain words what is on" '[ "$("$cmd" enable sddm 2>&1)" = "Linux Hello is on for the login screen." ]'
check "disable says in plain words what is off" '[ "$("$cmd" disable sddm 2>&1)" = "Linux Hello is off for the login screen. Your account password works as before." ]'

reset
sed -i '4i auth [success=done authinfo_unavail=ignore module_unknown=ignore default=die] pam_linuxhello.so context=login # linux-hello prototype' "$dir/login"
"$cmd" enable login >/dev/null
check "enable replaces the line of the prototype installer" '[ "$(count "$dir/login")" = 1 ] && ! grep -q prototype "$dir/login"'

reset
cp "$dir/login" "$dir/login.before"
"$cmd" enable login >/dev/null
"$cmd" disable login >/dev/null
check "disable gives back the file as it was" 'cmp -s "$dir/login" "$dir/login.before"'
check "disable removes the copy when the file equals it again" '[ ! -e "$dir/login.linuxhello-orig" ]'

reset
"$cmd" enable sudo login >/dev/null
"$cmd" disable --all >/dev/null
check "disable --all removes every line" '[ "$(count "$dir/login")" = 0 ] && [ "$(count "$dir/sudo")" = 0 ] && [ "$(count "$dir/sudo-i")" = 0 ]'

reset; cp "$dir/sudo-i" "$dir/before"
"$cmd" enable sudo >/dev/null
"$cmd" disable sudo >/dev/null
check "disable sudo gives back the file of sudo -i too" 'cmp -s "$dir/sudo-i" "$dir/before" && [ ! -e "$dir/sudo-i.linuxhello-orig" ]'
rm "$dir/sudo-i"
check "a computer without a file for sudo -i is no failure" '"$cmd" enable sudo >/dev/null && [ ! -e "$dir/sudo-i" ] && "$cmd" disable sudo >/dev/null'

# KDE's administrator window (ADR-0027, amendment of 2026-12-29, second part; #799). Ubuntu 26.04 ships polkit's PAM
# file in /usr/lib/pam.d alone, and polkit starts its helper as a unit.
reset
printf '#%%PAM-1.0\n@include common-auth\n@include common-account\n' > "$dir/vendor/polkit-1"
"$cmd" enable sudo >/dev/null
check "admin window: a polkit nobody has tried is left alone" '[ ! -e "$dir/polkit-1" ] && "$cmd" status > "$dir/status" \&\& grep -qx "sudo    enabled" "$dir/status"'
touch "$LH_POLKIT_HELPER_UNIT"
check "admin window: status says that it is left out" '"$cmd" status > "$dir/status" \&\& grep -q "^sudo    enabled (not for KDE.s administrator window;" "$dir/status"'
"$cmd" complete >/dev/null; "$cmd" complete >/dev/null
check "admin window: complete adds it once where sudo is on, before common-auth, with its own context" \
  '[ "$(count "$dir/polkit-1")" = 1 ] && [ "$(line_of "$dir/polkit-1" "context=admin-window # linux-hello")" = 2 ] && [ "$(line_of "$dir/polkit-1" common-auth)" = 3 ]'
check "admin window: the file of Ubuntu is not touched" '[ "$(count "$dir/vendor/polkit-1")" = 0 ]'
check "admin window: status is plain again" '"$cmd" status > "$dir/status" \&\& grep -qx "sudo    enabled" "$dir/status"'
check "admin window: disable sudo says so and leaves nothing behind" \
  '"$cmd" disable sudo > "$dir/said" && grep -q "off for sudo and KDE.s administrator window\\." "$dir/said" && [ -z "$(ls "$dir"/polkit-1* 2>/dev/null)" ]'
"$cmd" complete >/dev/null
check "admin window: complete turns nothing on where sudo is off" '[ -z "$(ls "$dir"/polkit-1* 2>/dev/null)" ]'
"$cmd" enable sudo >/dev/null; "$cmd" enable sudo >/dev/null
check "admin window: enable sudo turns it on, twice leaves one line" '[ "$(count "$dir/polkit-1")" = 1 ]'
"$cmd" disable --all >/dev/null
check "admin window: disable --all leaves nothing behind" '[ -z "$(ls "$dir"/polkit-1* 2>/dev/null)" ]'
"$cmd" enable sudo >/dev/null; echo '# mine' >> "$dir/polkit-1"; "$cmd" disable sudo >/dev/null
check "admin window: a copy that was changed is kept, without Linux Hello" 'grep -q "^# mine" "$dir/polkit-1" && [ "$(count "$dir/polkit-1")" = 0 ]'
rm -f "$dir"/polkit-1*
printf 'auth required pam_unix.so\n' > "$dir/polkit-1"; cp "$dir/polkit-1" "$dir/before"
"$cmd" enable sudo >/dev/null; "$cmd" disable sudo >/dev/null
check "admin window: the administrator's own file comes back as it was" 'cmp -s "$dir/polkit-1" "$dir/before" && [ "$(cd "$dir" && echo polkit-1*)" = polkit-1 ]'
rm -f "$dir"/polkit-1* "$dir/vendor/polkit-1" "$LH_POLKIT_HELPER_UNIT"

reset
check "an unknown context is refused" '! "$cmd" enable ssh 2>/dev/null'
check "a missing PAM file is refused" '! "$cmd" enable unlock 2>/dev/null'
printf 'session required pam_limits.so\n' > "$dir/kde"; cp "$dir/kde" "$dir/kde.before"
check "a file with no auth line is refused" '! "$cmd" enable unlock 2>/dev/null'
check "and is left as it was" 'cmp -s "$dir/kde" "$dir/kde.before"'
check "and no copy or temporary file is left behind" '[ "$(cd "$dir" && echo kde*)" = "kde kde.before" ]'

reset
"$cmd" enable sudo >/dev/null
"$cmd" status > "$dir/status"
check "status names what is enabled" 'grep -qx "sudo    enabled" "$dir/status" && grep -qx "login   disabled" "$dir/status"'

# A version that did not know /etc/pam.d/sudo-i turned Linux Hello on.
reset; cp "$dir/sudo-i" "$dir/before"
"$cmd" enable sudo >/dev/null; cp "$dir/before" "$dir/sudo-i"; rm "$dir/sudo-i.linuxhello-orig"
"$cmd" status > "$dir/status"
check "status says that sudo -i is left out" 'grep -q "^sudo    enabled (not for .sudo -i.;" "$dir/status"'
"$cmd" complete >/dev/null; "$cmd" complete >/dev/null; "$cmd" status > "$dir/status"
check "complete adds sudo -i once where sudo is on" '[ "$(count "$dir/sudo-i")" = 1 ] && [ "$(count "$dir/sudo")" = 1 ] && grep -qx "sudo    enabled" "$dir/status"'
reset; "$cmd" complete >/dev/null
check "complete turns nothing on where sudo is off" '[ "$(count "$dir/sudo-i")" = 0 ] && [ "$(count "$dir/sudo")" = 0 ]'

reset; rm -f "$dir"/kde*
cat > "$dir/vendor/kde" <<'PAM'
auth requisite pam_nologin.so
@include common-auth
PAM
"$cmd" enable unlock >/dev/null
check "unlock copies Plasma's file and adds the line to the copy" 'grep -q "context=unlock # linux-hello$" "$dir/kde" && [ "$(count "$dir/vendor/kde")" = 0 ]'
check "unlock keeps KDE's own services off the reader and the camera" 'cmp -s "$dir/kde-fingerprint" "$dir/share/kde-unavailable" && cmp -s "$dir/kde-face" "$dir/share/kde-unavailable"'
check "unlock lets the lock screen show the question" 'grep -q "ShowPromptInRegularAuthenticator=true" "$dir/xdg/kscreenlockerrc"'
"$cmd" disable --all >/dev/null
check "disable --all leaves nothing of the lock screen behind" '[ -z "$(ls "$dir"/kde* "$dir/xdg/kscreenlockerrc" 2>/dev/null)" ]'

# Plasma 6 has a service for a reader (ADR-0023, amendment of 2026-12-28; #789).
"$cmd" enable unlock >/dev/null # as the version before did it: everything in "kde"
echo 'auth required pam_fprintd.so' > "$dir/vendor/kde-fingerprint"
"$cmd" complete >/dev/null
check "complete moves the finger and the face to KDE's service for a reader" 'grep -q "context=unlock:pin # linux-hello$" "$dir/kde" && [ "$(count "$dir/kde")" = 1 ] && cmp -s "$dir/kde-fingerprint" "$dir/share/kde-sensors"'
check "and keeps KDE's service for a face off the camera" 'cmp -s "$dir/kde-face" "$dir/share/kde-unavailable"'
cat "$dir"/kde* > "$dir/once"; "$cmd" complete >/dev/null
check "complete changes nothing the second time" 'cat "$dir"/kde* | cmp -s - "$dir/once"'
"$cmd" disable unlock >/dev/null
check "disable unlock leaves nothing behind there either" '[ -z "$(ls "$dir"/kde* 2>/dev/null)" ]'
"$cmd" complete >/dev/null
check "complete turns nothing on where the lock screen is off" '[ -z "$(ls "$dir"/kde* 2>/dev/null)" ]'
"$cmd" enable unlock >/dev/null
check "enable uses both services at once" 'grep -q "context=unlock:pin # linux-hello$" "$dir/kde" && grep -q "^auth required pam_linuxhello.so context=unlock:sensors$" "$dir/kde-fingerprint"'
"$cmd" status > "$dir/status"
check "status names the lock screen" 'grep -qx "unlock  enabled" "$dir/status"'
"$cmd" disable --all >/dev/null; rm "$dir/vendor/kde-fingerprint"

reset
printf 'auth required pam_linuxhello.so context=sudo\n@include common-auth\n' > "$dir/sudo"; cp "$dir/sudo" "$dir/before"
check "a line somebody else wrote is refused and left alone" '! "$cmd" enable sudo 2>/dev/null && cmp -s "$dir/sudo" "$dir/before"'

# SDDM answers every question with the text typed before (ADR-0023, amendment of 2026-12-26, third part).
reset; cp "$dir/sddm" "$dir/sddm.before"
"$cmd" enable sddm >/dev/null
check "sddm: the password first, then accounts of this computer only, then Linux Hello, then Ubuntu's own stack" \
  '[ "$(line_of "$dir/sddm" pam_unix.so)" = 4 ] && [ "$(line_of "$dir/sddm" pam_localuser.so)" = 5 ] && [ "$(line_of "$dir/sddm" pam_linuxhello.so)" = 6 ] && [ "$(line_of "$dir/sddm" common-auth)" = 7 ]'
check "sddm: a right password goes on to Ubuntu's own stack, so that KDE Wallet gets it too" 'grep -qF "auth [success=2 default=ignore] pam_unix.so nullok # linux-hello" "$dir/sddm"'
check "sddm: an account of another directory never meets Linux Hello" 'grep -qF "auth [success=ignore default=1] pam_localuser.so # linux-hello" "$dir/sddm"'
check "sddm: Linux Hello refuses and gives way as everywhere else" 'grep -qF "auth [success=done authinfo_unavail=ignore module_unknown=ignore default=die] pam_linuxhello.so context=login # linux-hello" "$dir/sddm"'
"$cmd" enable sddm >/dev/null
check "sddm: enable twice leaves three lines" '[ "$(grep -c "# linux-hello" "$dir/sddm")" = 3 ]'
"$cmd" status > "$dir/status"
check "sddm: status names it" 'grep -qx "sddm    enabled" "$dir/status"'
"$cmd" disable sddm >/dev/null
check "sddm: disable gives back the file as it was" 'cmp -s "$dir/sddm" "$dir/sddm.before" && [ ! -e "$dir/sddm.linuxhello-orig" ]'
"$cmd" enable sddm >/dev/null; "$cmd" disable --all >/dev/null
check "sddm: disable --all removes it too" 'cmp -s "$dir/sddm" "$dir/sddm.before"'

# The layer over SDDM's theme (ADR-0016, amendment of 2026-12-28; #836).
switch="$dir/sddm.conf.d/zz-linuxhello.conf"; mkdir -p "$dir/themes/linuxhello" "$dir/sddm.conf.d" "$dir/sddm.vendor"
printf '[Theme]\nCurrent=kubuntu\n' > "$dir/sddm.vendor/20-kubuntu.conf"
printf '[Autologin]\nCurrent=no\n[Theme]\nCurrent = my theme \n' > "$dir/sddm.conf.d/kde_settings.conf"
listing() { (cd "$dir" && find themes sddm.conf.d sddm.vendor -type f | sort | xargs -d '\n' md5sum); }
"$cmd" enable sddm >/dev/null
check "layer: none without SDDM for Qt 6" '[ ! -e "$switch" ]'
printf '#!/bin/sh\n' > "$dir/greeter-qt6"; chmod 755 "$dir/greeter-qt6"; "$cmd" enable sddm >/dev/null
check "layer: none without the theme's files" '[ ! -e "$switch" ]'
touch "$dir/themes/linuxhello/Main.qml"; before=$(listing)
"$cmd" complete >/dev/null
check "layer: complete puts it over a login screen that has Linux Hello" 'grep -qx "Current=linuxhello" "$switch"'
check "layer: it knows the theme that was in use" 'grep -qx "below=my theme" "$dir/themes/linuxhello/theme.conf.user"'
once=$(listing); "$cmd" enable sddm >/dev/null; "$cmd" complete >/dev/null
check "layer: twice is the same as once" '[ "$(listing)" = "$once" ]'
"$cmd" disable sddm >/dev/null
check "layer: disable leaves the login screen as it was" '[ "$(listing)" = "$before" ]'
"$cmd" complete >/dev/null
check "layer: complete puts none where Linux Hello is off" '[ "$(listing)" = "$before" ]'
"$cmd" enable sddm >/dev/null; "$cmd" disable --all >/dev/null
check "layer: disable --all takes it away too" '[ "$(listing)" = "$before" ]'
printf '[Theme]\nCurrent=mine\n' > "$switch"; before=$(listing); "$cmd" enable sddm >/dev/null 2>&1; "$cmd" disable sddm >/dev/null
check "layer: a switch that somebody else wrote is left alone" '[ "$(listing)" = "$before" ]'
rm "$dir/sddm"
check "sddm: a computer without SDDM is refused" '! "$cmd" enable sddm 2>/dev/null'
check "sddm: and disabling it there is no failure" '"$cmd" disable sddm'

# The packages' own versions, as build-debs.sh writes them, against the bounds in the install scripts (#799).
bound() { sed -n "s/^$2=//p" "$here/$1/postinst"; }
older() { dpkg --compare-versions "$1" lt "$2"; }
check "an upgrade from a version of 2026 completes what is on" 'older 0.0.0+git20261229091008.19b3095-1~ubuntu26.04 "$(bound libpam-linuxhello complete_before)"'
check "an upgrade from a later version does not" '! older 0.0.0+git20270101000000.19b3095-1~ubuntu26.04 "$(bound libpam-linuxhello complete_before)"'
check "every bound has the 14 digits of a version" '[ "$(cat "$here"/*/{pre,post}inst 2>/dev/null | grep -oE "git20[0-9]+" | grep -cvxE "git[0-9]{14}")" = 0 ]'

echo "$pass passed, $fail failed"
[[ $fail -eq 0 ]]
