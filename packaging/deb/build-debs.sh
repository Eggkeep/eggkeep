#!/usr/bin/env bash
# Builds Eggkeep's Debian packages for the Ubuntu release this runs on, and writes them to a
# directory (default dist/deb). It signs and publishes nothing.
#
#   eggkeep-desktop    all a Plasma desktop needs, turned on for sudo and the lock screen
#   eggkeep            the Agent, the TPM provider, the face helper, the KeePassXC bridge,
#                         eggkeep-ctl and their system files
#   libpam-eggkeep     the PAM module and eggkeep-pam, which adds it to PAM files
#   eggkeep-passkeys   the virtual security key and the passkey window, and eggkeep-chrome, which
#                         tells Google Chrome to leave new passkeys to Eggkeep
#   eggkeep-greeter    the login screen for greetd, and eggkeep-greetd, which turns it on
#   eggkeep-settings   the page in KDE's System Settings; it needs Plasma 6, so not on Ubuntu 24.04
#   eggkeep-setup      the setup wizard for the first run
#   eggkeep-qml        the Qt Quick module that the four above share, and the icon
#
# Building needs Qt 6, and for the settings page KDE's KCMUtils.
#
#   packaging/deb/build-debs.sh [--release] [--out DIR] [--no-build]
#
# Run it on the release the packages are for: the TPM provider, the PAM module and the window link
# that release's libraries, and dpkg-shlibdeps reads the versions from it. The version is the crate
# version, the commit's time (UTC) and hash and the release, for example
# 0.1.0~alpha.1+git20270102093015.897bd01-1~ubuntu26.04, so a newer commit is a newer package. The date alone is
# not enough: apt then compares the hashes of two builds of one day and can take the newer for the older.
# With --release the version is the crate version alone, 0.1.0~alpha.1-1~ubuntu26.04. The ~ makes an alpha older
# than 0.1.0, and a build of a later commit is newer than the release before it. Only release-build.sh uses it.
#
# Fails closed: a missing tool or build output stops it. Files get the time of the last commit
# (SOURCE_DATE_EPOCH), owner root and fixed modes.
set -euo pipefail
umask 022 # the files a heredoc writes must be readable in the package, whatever the caller has set

root="$(git rev-parse --show-toplevel)"
cd "$root"
here="$root/packaging/deb"

out="$root/dist/deb"
build=yes
release=no
while [[ $# -gt 0 ]]; do
  case "$1" in
    --out) out="${2:?--out needs a directory}"; shift ;;
    --no-build) build=no ;;
    --release) release=yes ;;
    -h|--help) sed -n '2,29p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
  shift
done

die() { echo "build-debs: $*" >&2; exit 1; }
for tool in cargo jq dpkg-deb dpkg-shlibdeps; do
  command -v "$tool" >/dev/null || die "$tool is not installed"
done
# shellcheck source=/dev/null
. /etc/os-release
[[ "${ID:-}" == ubuntu && -n "${VERSION_ID:-}" ]] || die "not Ubuntu: the packages are built for the Ubuntu release they run on"

version="$(cargo metadata --format-version 1 --no-deps --locked |
  jq -r '.packages[] | select(.name == "eggkeep-agent") | .version')"
[[ -n "$version" ]] || die "no version for eggkeep-agent"
debversion="${version/-/\~}"
if [[ $release == no ]]; then
  debversion="$debversion+git$(TZ=UTC0 git log -1 --format=%cd --date=format-local:%Y%m%d%H%M%S).$(git rev-parse --short=7 HEAD)"
fi
debversion="$debversion-1~ubuntu$VERSION_ID"
SOURCE_DATE_EPOCH="$(git log -1 --format=%ct)"
export SOURCE_DATE_EPOCH

musl="$root/target/x86_64-unknown-linux-musl/release"
rel="$root/target/release"
plasma="$root/plasma/target/release"
settings=yes
if [[ "$VERSION_ID" == 24.04 ]]; then settings=no; fi # Plasma 5
if [[ $build == yes ]]; then
  # The same build as scripts/prototype/install.sh: what needs no library of the system is static.
  [[ -x /usr/lib/qt6/bin/qmake ]] || die "the passkey window needs Qt 6 (qt6-base-dev qt6-declarative-dev)"
  if [[ $settings == yes && ! -f /usr/include/KF6/KCMUtilsQuick/KQuickConfigModule ]]; then
    die "the settings page needs KDE's KCMUtils (libkf6kcmutils-dev libkf6coreaddons-dev)"
  fi
  cargo build --release --locked --target x86_64-unknown-linux-musl -p eggkeep-agent -p eggkeep-ctl \
    -p eggkeep-face-helper -p eggkeep-kpxc-bridge -p eggkeep-ctap -p eggkeep-login-settings
  cargo build --release --locked -p eggkeep-tpm-provider -p pam-eggkeep
  (cd "$root/plasma" && QMAKE=/usr/lib/qt6/bin/qmake cargo build --release --locked -p eggkeep-prompt -p eggkeep-greeter -p eggkeep-setup)
  QMAKE=/usr/lib/qt6/bin/qmake bash "$root/plasma/eggkeep-plasma/build-plugin.sh" >/dev/null
  if [[ $settings == yes ]]; then bash "$root/plasma/kcm/build-kcm.sh" >/dev/null; fi
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

# put <package> <mode> <source> <path in the package>
put() {
  [[ -f "$3" ]] || die "$3 not found (build first, or run without --no-build)"
  install -D -m "$2" "$3" "$work/$1$4"
}

# shlibs <package>: the Depends that dpkg-shlibdeps finds for the ELF files of the staged package.
shlibs() {
  local pkg=$1 elves=()
  while IFS= read -r -d '' f; do
    if [[ "$(head -c4 "$f" | od -An -c | tr -d ' ')" == '177ELF' ]]; then elves+=("$f"); fi
  done < <(find "$work/$pkg" -type f -print0)
  [[ ${#elves[@]} -gt 0 ]] || return 0
  mkdir -p "$work/shlibs/debian"
  printf 'Source: eggkeep\n\nPackage: %s\nArchitecture: amd64\n' "$pkg" > "$work/shlibs/debian/control"
  (cd "$work/shlibs" && dpkg-shlibdeps -O -l"$work/$pkg/usr/lib/x86_64-linux-gnu" "${elves[@]}" 2>/dev/null) |
    sed -n 's/^shlibs:Depends=//p'
}

# finish <package>: control file, maintainer scripts, copyright, times and modes, then the .deb.
finish() {
  local pkg=$1 deps
  local dir="$work/$pkg"
  install -D -m644 "$root/COPYING.LESSER" "$dir/usr/share/doc/$pkg/COPYING.LESSER"
  cat > "$dir/usr/share/doc/$pkg/copyright" <<EOF
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: eggkeep
Source: https://github.com/Eggkeep/eggkeep

Files: *
Copyright: The Eggkeep contributors
License: LGPL-3.0-or-later
 The full text is in /usr/share/common-licenses/LGPL-3 and, with the GPL-3 it
 builds on, in /usr/share/common-licenses/GPL-3.
EOF
  deps="$(shlibs "$pkg")"
  mkdir -p "$dir/DEBIAN"
  sed -e "s/@VERSION@/$debversion/g" -e "s/@SHLIBS@, //" "$here/$pkg/control" > "$dir/DEBIAN/control"
  if [[ $settings == no ]]; then sed -i "s/, eggkeep-settings (= $debversion)//" "$dir/DEBIAN/control"; fi
  if [[ -n "$deps" ]]; then sed -i "s/^Depends: /Depends: $deps, /" "$dir/DEBIAN/control"; fi
  printf 'Installed-Size: %s\n' "$(du -sk --exclude=DEBIAN "$dir" | cut -f1)" >> "$dir/DEBIAN/control"
  for script in preinst postinst prerm postrm; do
    if [[ -f "$here/$pkg/$script" ]]; then install -m755 "$here/$pkg/$script" "$dir/DEBIAN/$script"; fi
  done
  for file in triggers templates; do
    if [[ -f "$here/$pkg/$file" ]]; then install -m644 "$here/$pkg/$file" "$dir/DEBIAN/$file"; fi
  done
  # Every file under /etc is a conffile: dpkg keeps the administrator's changes on an upgrade.
  if [[ -d "$dir/etc" ]]; then
    (cd "$dir" && find etc -type f | sort | sed 's#^#/#') > "$dir/DEBIAN/conffiles"
    chmod 644 "$dir/DEBIAN/conffiles"
  fi
  (cd "$dir" && find . -path ./DEBIAN -prune -o -type f -printf '%P\0' | sort -z | xargs -0r md5sum) > "$dir/DEBIAN/md5sums"
  chmod 644 "$dir/DEBIAN/control" "$dir/DEBIAN/md5sums"
  find "$dir" -type d -exec chmod 755 {} +
  find "$dir" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
  dpkg-deb --root-owner-group -Zxz --build "$dir" "$out/${pkg}_${debversion}_amd64.deb" >/dev/null
  echo "$out/${pkg}_${debversion}_amd64.deb"
}

sec="$root/security"
# Ubuntu 24.04 has polkit 124, which cannot name the caller's unit: it has rules of its own (#666).
rules="$sec/polkit"
if [[ "$VERSION_ID" == 24.04 ]]; then rules="$rules/ubuntu-24.04"; fi
units=/usr/lib/systemd/system
polkit=/usr/share/polkit-1

p=eggkeep
for f in agent face-helper kpxc-bridge; do put $p 755 "$musl/eggkeep-$f" "/usr/libexec/eggkeep/eggkeep-$f"; done
put $p 755 "$rel/eggkeep-tpm-provider" /usr/libexec/eggkeep/eggkeep-tpm-provider
put $p 755 "$musl/eggkeep-ctl" /usr/bin/eggkeep-ctl
put $p 755 "$here/eggkeep-face" /usr/sbin/eggkeep-face
for f in agent.service tpm-provider.service kpxc-bridge@.socket kpxc-bridge@.service face.socket face@.service face-enrol.socket face-enrol@.service; do
  put $p 644 "$sec/systemd/eggkeep-$f" "$units/eggkeep-$f"
done
put $p 644 "$sec/systemd/eggkeep.sysusers" /usr/lib/sysusers.d/eggkeep.conf
for f in agent tpm-provider kpxc-bridge face-helper face-enrol; do put $p 644 "$sec/apparmor/eggkeep-$f" "/etc/apparmor.d/eggkeep-$f"; done
put $p 644 "$sec/dbus/io.github.Eggkeep.Agent1.conf" /usr/share/dbus-1/system.d/io.github.Eggkeep.Agent1.conf
put $p 644 "$sec/dbus/io.github.Eggkeep.Agent1.service" /usr/share/dbus-1/system-services/io.github.Eggkeep.Agent1.service
put $p 644 "$rules/50-eggkeep-agent.rules" $polkit/rules.d/50-eggkeep-agent.rules
put $p 644 "$rules/52-eggkeep-kpxc-bridge.rules" $polkit/rules.d/52-eggkeep-kpxc-bridge.rules
put $p 644 "$sec/polkit/io.github.Eggkeep.policy" $polkit/actions/io.github.Eggkeep.policy
put $p 644 "$root/plasma/autostart/eggkeep-notify.desktop" /etc/xdg/autostart/eggkeep-notify.desktop
# Where the administrator places policy files. The Agent refuses the directory if anyone but root can
# change it or its parent, so both get their mode here and not from an administrator's umask.
install -d -m755 "$work/$p/etc/eggkeep" "$work/$p/etc/eggkeep/policy.d"
put $p 644 "$root/policy/policy.example.toml" /usr/share/doc/eggkeep/policy.example.toml
finish $p

p=libpam-eggkeep
put $p 644 "$rel/libpam_eggkeep.so" /usr/lib/x86_64-linux-gnu/security/pam_eggkeep.so
put $p 755 "$here/eggkeep-pam" /usr/sbin/eggkeep-pam
for f in scripts/prototype/pam-insert.awk scripts/prototype/lock-screen-pam.sh crates/pam-eggkeep/pam.d/kde-unavailable crates/pam-eggkeep/pam.d/kde-sensors; do
  put $p 644 "$root/$f" "/usr/share/eggkeep/pam/$(basename "$f")"
done
for f in Main.qml metadata.desktop theme.conf; do
  put $p 644 "$root/plasma/sddm/$f" "/usr/share/sddm/themes/eggkeep/$f"
done
finish $p

p=eggkeep-passkeys
window="$root/plasma/eggkeep-prompt"
put $p 755 "$musl/eggkeep-ctap" /usr/libexec/eggkeep/eggkeep-ctap
put $p 755 "$plasma/eggkeep-prompt" /usr/libexec/eggkeep/eggkeep-prompt
put $p 755 "$here/eggkeep-chrome" /usr/sbin/eggkeep-chrome
for f in "$window"/qml/*.qml; do put $p 644 "$f" "/usr/share/eggkeep/prompt/$(basename "$f")"; done
put $p 644 "$window/eggkeep-prompt.desktop" /usr/share/applications/eggkeep-prompt.desktop
# The desktop's colours for that window: run when a desktop starts and when its colours change.
put $p 755 "$root/plasma/colours/eggkeep-colours" /usr/libexec/eggkeep/eggkeep-colours
mkdir -p "$work/$p/usr/lib/systemd/user/graphical-session.target.wants"
for f in service path; do
  put $p 644 "$root/plasma/colours/eggkeep-colours.$f" "/usr/lib/systemd/user/eggkeep-colours.$f"
  ln -s "../eggkeep-colours.$f" "$work/$p/usr/lib/systemd/user/graphical-session.target.wants/eggkeep-colours.$f"
done
put $p 644 "$sec/dbus/io.github.Eggkeep.Ctap1.conf" /usr/share/dbus-1/system.d/io.github.Eggkeep.Ctap1.conf
put $p 644 "$rules/51-eggkeep-prompt.rules" $polkit/rules.d/51-eggkeep-prompt.rules
for f in ctap prompt; do put $p 644 "$sec/apparmor/eggkeep-$f" "/etc/apparmor.d/eggkeep-$f"; done
for f in ctap.service prompt@.service; do put $p 644 "$sec/systemd/eggkeep-$f" "$units/eggkeep-$f"; done
for f in "$sec"/udev/7[012]-eggkeep-*.rules; do put $p 644 "$f" "/usr/lib/udev/rules.d/$(basename "$f")"; done
finish $p

# In Qt's own folder: System Settings sets no import path of its own (spike 0450), and the window and
# the login screen look there too.
p=eggkeep-qml
link=/io/github/Eggkeep/AgentLink
for f in libio_github_Eggkeep_AgentLink.so qmldir plugin.qmltypes; do put $p 644 "$plasma/qml$link/$f" "/usr/lib/x86_64-linux-gnu/qt6/qml$link/$f"; done
put $p 644 "$window/eggkeep.svg" /usr/share/icons/hicolor/scalable/apps/eggkeep.svg
finish $p

p=eggkeep-setup
wizard="$root/plasma/eggkeep-setup"
put $p 755 "$plasma/eggkeep-setup" /usr/bin/eggkeep-setup
for f in "$wizard"/qml/*; do put $p 644 "$f" "/usr/share/eggkeep/setup/$(basename "$f")"; done
put $p 644 "$wizard/eggkeep-setup.desktop" /usr/share/applications/eggkeep-setup.desktop
put $p 644 "$wizard/eggkeep-setup-first-run.desktop" /etc/xdg/autostart/eggkeep-setup-first-run.desktop
finish $p

p=eggkeep-greeter
put $p 755 "$plasma/eggkeep-greeter" /usr/bin/eggkeep-greeter
put $p 755 "$here/eggkeep-greetd" /usr/sbin/eggkeep-greetd
put $p 755 "$here/eggkeep-login-screen" /usr/libexec/eggkeep/eggkeep-login-screen
# The service behind the page "Login page" in System Settings (ADR-0039).
put $p 755 "$musl/eggkeep-login-settings" /usr/libexec/eggkeep/eggkeep-login-settings
for f in login-settings login-screen-on login-screen-off; do put $p 644 "$sec/systemd/eggkeep-$f.service" "$units/eggkeep-$f.service"; done
put $p 644 "$sec/systemd/eggkeep-login.sysusers" /usr/lib/sysusers.d/eggkeep-login.conf
put $p 644 "$sec/apparmor/eggkeep-login-settings" /etc/apparmor.d/eggkeep-login-settings
put $p 644 "$sec/dbus/io.github.Eggkeep.LoginScreen1.conf" /usr/share/dbus-1/system.d/io.github.Eggkeep.LoginScreen1.conf
put $p 644 "$sec/dbus/io.github.Eggkeep.LoginScreen1.service" /usr/share/dbus-1/system-services/io.github.Eggkeep.LoginScreen1.service
put $p 644 "$rules/53-eggkeep-login.rules" $polkit/rules.d/53-eggkeep-login.rules
put $p 644 "$sec/polkit/io.github.Eggkeep.login-screen.policy" $polkit/actions/io.github.Eggkeep.login-screen.policy
for f in "$root"/plasma/auth-prompt/io/github/Eggkeep/AuthPrompt/*; do put $p 644 "$f" "/usr/lib/eggkeep/qml/io/github/Eggkeep/AuthPrompt/$(basename "$f")"; done
for f in "$root"/plasma/eggkeep-greeter/qml/*; do put $p 644 "$f" "/usr/share/eggkeep/greeter/$(basename "$f")"; done
finish $p

if [[ $settings == yes ]]; then
  p=eggkeep-settings
  pages=plasma/kcms/systemsettings
  for f in "$root"/plasma/kcm/kcm_eggkeep*.json; do
    page=$(basename "$f" .json).so
    put $p 644 "$root/plasma/target/kcm/$pages/$page" "/usr/lib/x86_64-linux-gnu/qt6/plugins/$pages/$page"
  done
  put $p 644 "$root/plasma/kcm/settings-eggkeep.desktop" /usr/share/systemsettings/categories/settings-eggkeep.desktop
  finish $p
fi

# Only dependencies and the scripts that turn Eggkeep on and off.
p=eggkeep-desktop
mkdir -p "$work/$p"
finish $p
