#!/usr/bin/env bash
# Checks the packages that build-debs.sh made, without installing them: each holds the files it
# must, every file under /etc is a conffile, the programs are executable and nothing else is,
# nothing is owned by anyone but root, the versions agree, and the PAM module's package depends on
# the services' package of the same version. Needs dpkg-deb.
#
#   packaging/deb/test-debs.sh <dir with the .deb files>
# shellcheck disable=SC2015 # ok and bad always succeed, so "A && ok || bad" is an if-then-else here
set -uo pipefail
dir="${1:?usage: test-debs.sh <dir>}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
pass=0; fail=0
ok() { pass=$((pass + 1)); echo "ok   $1"; }
bad() { fail=$((fail + 1)); echo "FAIL $1: $2"; }

one() { # package: the only .deb of that package in dir
  local f=("$dir/$1"_*_amd64.deb)
  [[ ${#f[@]} -eq 1 && -f "${f[0]}" ]] && echo "${f[0]}"
}

lib=usr/libexec/eggkeep
units=usr/lib/systemd/system
polkit=usr/share/polkit-1
qml=usr/lib/x86_64-linux-gnu/qt6/qml/io/github/Eggkeep
declare -A must=(
  [eggkeep-desktop]="usr/share/doc/eggkeep-desktop/copyright"
  [eggkeep]="$lib/eggkeep-agent $lib/eggkeep-tpm-provider $lib/eggkeep-face-helper $lib/eggkeep-kpxc-bridge usr/bin/eggkeep-ctl usr/sbin/eggkeep-face $units/eggkeep-agent.service $units/eggkeep-tpm-provider.service $units/eggkeep-kpxc-bridge@.socket $units/eggkeep-kpxc-bridge@.service $units/eggkeep-face.socket $units/eggkeep-face@.service $units/eggkeep-face-enrol.socket $units/eggkeep-face-enrol@.service usr/lib/sysusers.d/eggkeep.conf etc/apparmor.d/eggkeep-agent etc/apparmor.d/eggkeep-tpm-provider etc/apparmor.d/eggkeep-kpxc-bridge etc/apparmor.d/eggkeep-face-helper etc/apparmor.d/eggkeep-face-enrol usr/share/dbus-1/system.d/io.github.Eggkeep.Agent1.conf usr/share/dbus-1/system-services/io.github.Eggkeep.Agent1.service $polkit/rules.d/50-eggkeep-agent.rules $polkit/rules.d/52-eggkeep-kpxc-bridge.rules $polkit/actions/io.github.Eggkeep.policy etc/xdg/autostart/eggkeep-notify.desktop usr/share/doc/eggkeep/policy.example.toml usr/share/doc/eggkeep/copyright"
  [libpam-eggkeep]="usr/lib/x86_64-linux-gnu/security/pam_eggkeep.so usr/sbin/eggkeep-pam usr/share/eggkeep/pam/pam-insert.awk usr/share/eggkeep/pam/lock-screen-pam.sh usr/share/eggkeep/pam/kde-unavailable usr/share/eggkeep/pam/kde-sensors usr/share/sddm/themes/eggkeep/Main.qml usr/share/sddm/themes/eggkeep/metadata.desktop usr/share/sddm/themes/eggkeep/theme.conf usr/share/doc/libpam-eggkeep/copyright"
  [eggkeep-passkeys]="$lib/eggkeep-ctap $lib/eggkeep-prompt usr/sbin/eggkeep-chrome usr/share/eggkeep/prompt/Main.qml usr/share/eggkeep/prompt/Prompt.qml usr/share/eggkeep/prompt/KeepsKeyboard.qml usr/share/eggkeep/prompt/MethodPicture.qml usr/share/eggkeep/prompt/Colours.qml $lib/eggkeep-colours usr/lib/systemd/user/eggkeep-colours.service usr/lib/systemd/user/eggkeep-colours.path usr/share/dbus-1/system.d/io.github.Eggkeep.Ctap1.conf $polkit/rules.d/51-eggkeep-prompt.rules etc/apparmor.d/eggkeep-ctap etc/apparmor.d/eggkeep-prompt $units/eggkeep-ctap.service $units/eggkeep-prompt@.service usr/lib/udev/rules.d/70-eggkeep-uhid.rules usr/lib/udev/rules.d/71-eggkeep-session-key.rules usr/lib/udev/rules.d/72-eggkeep-uhid-input.rules usr/share/applications/eggkeep-prompt.desktop usr/share/doc/eggkeep-passkeys/copyright"
  [eggkeep-qml]="$qml/AgentLink/qmldir $qml/AgentLink/plugin.qmltypes $qml/AgentLink/libio_github_Eggkeep_AgentLink.so usr/share/icons/hicolor/scalable/apps/eggkeep.svg usr/share/doc/eggkeep-qml/copyright"
  [eggkeep-setup]="usr/bin/eggkeep-setup usr/share/eggkeep/setup/Main.qml usr/share/eggkeep/setup/FirstRun.qml usr/share/eggkeep/setup/Setup.qml usr/share/eggkeep/setup/Colours.qml usr/share/eggkeep/setup/Countdown.qml usr/share/eggkeep/setup/KeepsKeyboard.qml usr/share/eggkeep/setup/Hands.qml usr/share/eggkeep/setup/FingerPrint.qml usr/share/eggkeep/setup/setup.js usr/share/eggkeep/setup/pin.js usr/share/eggkeep/setup/PinFirst.qml usr/share/eggkeep/setup/pinwindow.js usr/share/eggkeep/setup/fingers.js usr/share/eggkeep/setup/face.js usr/share/eggkeep/setup/eggkeep.svg usr/share/applications/eggkeep-setup.desktop etc/xdg/autostart/eggkeep-setup-first-run.desktop usr/share/doc/eggkeep-setup/copyright"
  [eggkeep-greeter]="usr/bin/eggkeep-greeter usr/sbin/eggkeep-greetd $lib/eggkeep-login-screen $lib/eggkeep-login-settings $units/eggkeep-login-settings.service $units/eggkeep-login-screen-on.service $units/eggkeep-login-screen-off.service usr/lib/sysusers.d/eggkeep-login.conf etc/apparmor.d/eggkeep-login-settings usr/share/dbus-1/system.d/io.github.Eggkeep.LoginScreen1.conf usr/share/dbus-1/system-services/io.github.Eggkeep.LoginScreen1.service $polkit/rules.d/53-eggkeep-login.rules $polkit/actions/io.github.Eggkeep.login-screen.policy usr/lib/eggkeep/qml/io/github/Eggkeep/AuthPrompt/qmldir usr/lib/eggkeep/qml/io/github/Eggkeep/AuthPrompt/AuthPrompt.qml usr/share/eggkeep/greeter/Main.qml usr/share/eggkeep/greeter/Greeter.qml usr/share/eggkeep/greeter/greeter.js usr/share/eggkeep/greeter/MethodPicture.qml usr/share/eggkeep/greeter/eggkeep.svg usr/share/doc/eggkeep-greeter/copyright"
  [eggkeep-settings]="usr/lib/x86_64-linux-gnu/qt6/plugins/plasma/kcms/systemsettings/kcm_eggkeep.so usr/lib/x86_64-linux-gnu/qt6/plugins/plasma/kcms/systemsettings/kcm_eggkeep_pin.so usr/lib/x86_64-linux-gnu/qt6/plugins/plasma/kcms/systemsettings/kcm_eggkeep_fingerprint.so usr/lib/x86_64-linux-gnu/qt6/plugins/plasma/kcms/systemsettings/kcm_eggkeep_face.so usr/lib/x86_64-linux-gnu/qt6/plugins/plasma/kcms/systemsettings/kcm_eggkeep_passkeys.so usr/lib/x86_64-linux-gnu/qt6/plugins/plasma/kcms/systemsettings/kcm_eggkeep_methods.so usr/lib/x86_64-linux-gnu/qt6/plugins/plasma/kcms/systemsettings/kcm_eggkeep_login.so usr/share/systemsettings/categories/settings-eggkeep.desktop usr/share/doc/eggkeep-settings/copyright"
)
executables="$lib/eggkeep-agent $lib/eggkeep-tpm-provider $lib/eggkeep-face-helper $lib/eggkeep-kpxc-bridge $lib/eggkeep-ctap $lib/eggkeep-prompt $lib/eggkeep-colours usr/bin/eggkeep-ctl usr/bin/eggkeep-greeter usr/bin/eggkeep-setup usr/sbin/eggkeep-pam usr/sbin/eggkeep-face usr/sbin/eggkeep-greetd $lib/eggkeep-login-screen $lib/eggkeep-login-settings usr/sbin/eggkeep-chrome"

services="$(one eggkeep)" || { bad "the services package is there" "no single eggkeep_*.deb in $dir"; echo "$pass passed, $fail failed"; exit 1; }
version="$(dpkg-deb --field "$services" Version)"
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(~(alpha|beta|rc)\.[0-9]+)?(\+git[0-9]{14}\.[0-9a-f]{7})?-1~ubuntu2[46]\.04$ ]] \
  && ok "the version is a release's, or has the commit's time, so a later build of one day is newer" \
  || bad "the version is a release's, or has the commit's time, so a later build of one day is newer" "$version"

# The settings page needs Plasma 6, which Ubuntu 24.04 does not have.
packages="eggkeep libpam-eggkeep eggkeep-passkeys eggkeep-qml eggkeep-greeter eggkeep-setup eggkeep-desktop"
[[ $version == *~ubuntu24.04 ]] || packages="$packages eggkeep-settings"
for pkg in $packages; do
  deb="$(one "$pkg")" || { bad "$pkg is there" "no single ${pkg}_*.deb"; continue; }
  listing="$(dpkg-deb --contents "$deb")"
  paths="$(awk '{print $6}' <<<"$listing" | sed 's#^\./##')"
  missing=""
  for f in ${must[$pkg]}; do grep -qxF "$f" <<<"$paths" || missing="$missing $f"; done
  [[ -z "$missing" ]] && ok "$pkg holds every file it must" || bad "$pkg holds every file it must" "missing$missing"

  owners="$(awk '$2 != "root/root" {print $6}' <<<"$listing")"
  [[ -z "$owners" ]] && ok "$pkg: every file belongs to root" || bad "$pkg: every file belongs to root" "$owners"

  wrong=""
  while read -r mode _ _ _ _ path; do
    [[ $mode == -* ]] || continue
    path="${path#./}"
    if grep -qwF "$path" <<<"$executables"; then want=-rwxr-xr-x; else want=-rw-r--r--; fi
    [[ $mode == "$want" ]] || wrong="$wrong $path($mode)"
  done <<<"$listing"
  [[ -z "$wrong" ]] && ok "$pkg: programs are 0755, every other file 0644" || bad "$pkg: programs are 0755, every other file 0644" "$wrong"

  etc="$(grep '^etc/' <<<"$paths" | grep -v '/$' | sed 's#^#/#' | sort)"
  conf="$(dpkg-deb --ctrl-tarfile "$deb" | tar -xOf - ./conffiles 2>/dev/null | sort)"
  [[ "$etc" == "$conf" ]] && ok "$pkg: every file under /etc is a conffile" || bad "$pkg: every file under /etc is a conffile" "etc: [$etc] conffiles: [$conf]"

  [[ "$(dpkg-deb --field "$deb" Version)" == "$version" ]] && ok "$pkg has version $version" || bad "$pkg has version $version" "$(dpkg-deb --field "$deb" Version)"
  [[ "$(basename "$deb")" == "${pkg}_${version}_amd64.deb" ]] && ok "$pkg: file name matches the control fields" || bad "$pkg: file name matches the control fields" "$(basename "$deb")"
done

pam="$(one libpam-eggkeep)" && {
  dpkg-deb --field "$pam" Depends | grep -qF "eggkeep (= $version)" \
    && ok "the PAM module needs the services of the same version" \
    || bad "the PAM module needs the services of the same version" "$(dpkg-deb --field "$pam" Depends)"
  dpkg-deb --ctrl-tarfile "$pam" | tar -tf - | grep -qx './prerm' \
    && ok "the PAM package has a prerm that takes its lines out of PAM" \
    || bad "the PAM package has a prerm that takes its lines out of PAM" "no prerm"
}
twice="$(for deb in "$dir"/*.deb; do dpkg-deb --contents "$deb" | awk '$1 ~ /^-/ {print $6}'; done | sort | uniq -d)"
[[ -z "$twice" ]] && ok "no file is in two packages" || bad "no file is in two packages" "$twice"
greeter="$(one eggkeep-greeter)" && {
  dpkg-deb --ctrl-tarfile "$greeter" | tar -xOf - ./prerm 2>/dev/null | grep -q 'eggkeep-greetd disable' \
    && ok "the greeter package gives greetd its own login screen back on removal" \
    || bad "the greeter package gives greetd its own login screen back on removal" "no such line in prerm"
}
passkeys="$(one eggkeep-passkeys)" && {
  dpkg-deb --ctrl-tarfile "$passkeys" | tar -xOf - ./prerm 2>/dev/null | grep -q 'eggkeep-chrome disable' \
    && ok "the passkeys package gives Chrome its own passkeys back on removal" \
    || bad "the passkeys package gives Chrome its own passkeys back on removal" "no such line in prerm"
}
desktop="$(one eggkeep-desktop)" && {
  needs="$(dpkg-deb --field "$desktop" Depends)"; lacks=""
  for pkg in $packages; do
    case "$pkg" in eggkeep-desktop|eggkeep-qml|eggkeep-greeter) continue ;; esac
    grep -qF "$pkg (= $version)" <<<"$needs" || lacks="$lacks $pkg"
  done
  [[ -z "$lacks" ]] && ok "eggkeep-desktop brings everything but the login screen" || bad "eggkeep-desktop brings everything but the login screen" "$lacks"
  if [[ $version == *~ubuntu24.04 ]]; then
    ! grep -q eggkeep-settings <<<"$needs" && ok "and asks for no settings page on Ubuntu 24.04" || bad "and asks for no settings page on Ubuntu 24.04" "$needs"
  fi
}
dpkg-deb --ctrl-tarfile "$(one eggkeep-greeter)" | tar -xOf - ./triggers 2>/dev/null | grep -qx 'interest-noawait /usr/bin/sddm' \
  && ok "the greeter package hears of an update of SDDM" || bad "the greeter package hears of an update of SDDM" "no trigger"
dpkg-deb --ctrl-tarfile "$desktop" | tar -xOf - ./triggers 2>/dev/null | grep -qx 'interest-noawait eggkeep-next-step' \
  && ok "eggkeep-desktop says the next step after everything else" || bad "eggkeep-desktop says the next step after everything else" "no trigger"
dpkg-deb --ctrl-tarfile "$desktop" | tar -xOf - ./templates 2>/dev/null | grep -qx 'Template: eggkeep-desktop/use-for' \
  && ok "eggkeep-desktop asks where to use Eggkeep" || bad "eggkeep-desktop asks where to use Eggkeep" "no template"
dpkg-deb --field "$services" Depends | grep -q 'libtss2-esys' \
  && ok "the services depend on the TSS2 library the provider links" \
  || bad "the services depend on the TSS2 library the provider links" "$(dpkg-deb --field "$services" Depends)"

policy="$(dpkg-deb --contents "$services" | awk '$6 ~ /^\.\/etc\/eggkeep\// {print $1, $2, $6}' | sort)"
[[ "$policy" == $'drwxr-xr-x root/root ./etc/eggkeep/\ndrwxr-xr-x root/root ./etc/eggkeep/policy.d/' ]] \
  && ok "the services bring /etc/eggkeep/policy.d, which only root can change, and no policy in it" \
  || bad "the services bring /etc/eggkeep/policy.d, which only root can change, and no policy in it" "$policy"

# The provider loads the driver for /dev/tpmrm0 at run time, so dpkg-shlibdeps cannot see it.
dpkg-deb --field "$services" Depends | grep -q 'libtss2-tcti-device' \
  && ok "the services depend on the TSS2 driver for the TPM device" \
  || bad "the services depend on the TSS2 driver for the TPM device" "$(dpkg-deb --field "$services" Depends)"

# A new unit, profile, rule or bus file that build-debs.sh forgets must not go unnoticed.
all="$(for deb in "$dir"/*.deb; do dpkg-deb --contents "$deb" | awk '{print $6}'; done | sed 's#.*/##' | sort -u)"
forgotten=""
while IFS= read -r f; do
  f="$(basename "$f")"
  f=${f/%.sysusers/.conf}
  grep -qxF "$f" <<<"$all" || forgotten="$forgotten $f"
done < <(find "$root/security" -type f \( -name '*.service' -o -name '*.socket' -o -name '*.rules' -o -name '*.conf' -o -name '*.policy' -o -name '*.sysusers' -o -path '*/apparmor/eggkeep-*' \))
[[ -z "$forgotten" ]] && ok "every file of security/ is in a package" || bad "every file of security/ is in a package" "$forgotten"

echo "$pass passed, $fail failed"
[[ $fail -eq 0 ]]
