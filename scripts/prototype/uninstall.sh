#!/usr/bin/env bash
# Removes the Eggkeep prototype that scripts/prototype/install.sh installed: the Eggkeep
# lines in /etc/pam.d/sudo, kde, login and greetd first, then greetd's own command, then the
# services, the greeter and their files. The lock screen's kde-fingerprint and kde-face files and a
# copy of kde that install.sh made go too (scripts/prototype/lock-screen-pam.sh).
#
#   scripts/prototype/uninstall.sh            remove; keep the PIN records in /var/lib/eggkeep
#   scripts/prototype/uninstall.sh --purge    also delete /var/lib/eggkeep (the PIN key blobs
#                                             and the lockout record; a PIN set later starts afresh)
#
# The PAM lines go first, so that sudo never points at a module that is gone. Each PAM file keeps
# everything else as it is now; the copy install.sh made (<file>.eggkeep-orig) is removed only
# when the file then equals it again.
set -euo pipefail

purge=no
for arg in "$@"; do
  case "$arg" in
    --purge) purge=yes ;;
    -h|--help) sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done
[[ $EUID -ne 0 ]] || { echo "run as your own user, not root" >&2; exit 1; }

MARK="# eggkeep prototype"
# shellcheck source=scripts/prototype/lock-screen-pam.sh
source "$(dirname "$0")/lock-screen-pam.sh"
for file in /etc/pam.d/sudo /etc/pam.d/kde /etc/pam.d/login /etc/pam.d/greetd; do
  [[ -f "$file" ]] || continue
  if grep -qF "$MARK" "$file"; then
    tmp=$(mktemp)
    grep -vF "$MARK" "$file" > "$tmp"
    sudo install -m644 "$tmp" "$file"
    rm -f "$tmp"
    echo "removed the Eggkeep line from $file"
  fi
  if [[ -f "$file.eggkeep-orig" ]] && sudo cmp -s "$file" "$file.eggkeep-orig"; then
    sudo rm -f "$file.eggkeep-orig"
  fi
done
lock_screen_uninstall

# greetd gets its own command back (what install.sh --greeter replaced); a running greetd keeps the
# greeter on screen until it restarts.
config=/etc/greetd/config.toml
if [[ -f "$config.eggkeep-orig" ]] && grep -qF "$MARK" "$config"; then
  sudo cp -p "$config.eggkeep-orig" "$config"
  sudo rm -f "$config.eggkeep-orig"
  echo "gave greetd its own command back in $config (sudo systemctl restart greetd shows it)"
fi
# What install.sh --passkeys added. The helper stops first, and every virtual key goes with it; a
# profile is never unloaded while its program still runs.
sudo systemctl disable --now eggkeep-ctap >/dev/null 2>&1 || true
sudo systemctl stop 'eggkeep-prompt@*.service' >/dev/null 2>&1 || true
if [[ -n $(systemctl list-units --state=active,activating,deactivating --no-legend --plain eggkeep-ctap.service 'eggkeep-prompt@*.service') ]]; then
  echo "the virtual security key or its window is still running; stopped before unloading its AppArmor profile. Run this script again." >&2
  exit 1
fi
sudo apparmor_parser -R /etc/apparmor.d/eggkeep-ctap 2>/dev/null || true
sudo apparmor_parser -R /etc/apparmor.d/eggkeep-prompt 2>/dev/null || true
sudo rm -f /usr/libexec/eggkeep/eggkeep-ctap /usr/libexec/eggkeep/eggkeep-prompt \
  /etc/apparmor.d/eggkeep-ctap /etc/apparmor.d/eggkeep-prompt \
  /etc/polkit-1/rules.d/51-eggkeep-prompt.rules \
  /usr/share/applications/eggkeep-prompt.desktop /usr/share/icons/hicolor/scalable/apps/eggkeep.svg \
  /usr/share/dbus-1/system.d/io.github.Eggkeep.Ctap1.conf \
  /usr/lib/systemd/system/eggkeep-ctap.service /usr/lib/systemd/system/eggkeep-prompt@.service
if compgen -G '/usr/lib/udev/rules.d/7[012]-eggkeep-*.rules' >/dev/null; then
  sudo rm -f /usr/lib/udev/rules.d/7[012]-eggkeep-*.rules
  # Without the rule udev leaves /dev/uhid as it is, so it is given back to root here.
  sudo udevadm control --reload
  if [[ -c /dev/uhid ]]; then sudo chown root:root /dev/uhid; sudo chmod 600 /dev/uhid; fi
fi
sudo rm -rf /usr/lib/eggkeep/qml /usr/share/eggkeep/greeter /usr/share/eggkeep/prompt
# What install.sh --settings added: the System Settings pages, their category and the Agent Link in Qt's own folders.
if [[ -x /usr/lib/qt6/bin/qtpaths ]]; then
  sudo rm -f "$(/usr/lib/qt6/bin/qtpaths --query QT_INSTALL_PLUGINS)"/plasma/kcms/systemsettings/kcm_eggkeep*.so
  sudo rm -f /usr/share/systemsettings/categories/settings-eggkeep.desktop
  sudo rm -rf "$(/usr/lib/qt6/bin/qtpaths --query QT_INSTALL_QML)/io/github/Eggkeep"
fi
sudo rm -f /usr/bin/eggkeep-greeter
sudo rmdir /usr/lib/eggkeep /usr/share/eggkeep 2>/dev/null || true

sudo systemctl disable --now eggkeep-agent eggkeep-tpm-provider eggkeep-face.socket eggkeep-face-enrol.socket >/dev/null 2>&1 || true
# Stopping the sockets does not end a face check or recording that is already running. Stop every
# instance of the face units too, and leave the profiles loaded if one is still active: unloading
# them would leave a root helper and Howdy running unconfined.
# The bridge's sockets and a bridge that is answering; the person's passkey file stays where it is.
sudo systemctl stop 'eggkeep-kpxc-bridge@*.socket' 'eggkeep-kpxc-bridge@*.service' >/dev/null 2>&1 || true
sudo systemctl stop 'eggkeep-face@*.service' 'eggkeep-face-enrol@*.service' >/dev/null 2>&1 || true
if [[ -n $(systemctl list-units --state=active,activating,deactivating --no-legend --plain 'eggkeep-face@*.service' 'eggkeep-face-enrol@*.service') ]]; then
  echo "a face check is still running; stopped before unloading the AppArmor profiles. Run this script again." >&2
  exit 1
fi
# What install.sh --face added: the unit's drop-in and the ACL on Howdy's models.
sudo rm -f /etc/systemd/system/eggkeep-agent.service.d/50-face-prototype.conf
# What install.sh --greeter added: the greeter's account as a prompt host.
sudo rm -f /etc/systemd/system/eggkeep-agent.service.d/50-greeter-prompt-host.conf
sudo rmdir /etc/systemd/system/eggkeep-agent.service.d 2>/dev/null || true
for models in /lib/security/howdy/models /etc/howdy/models; do
  if [[ -d $models ]] && command -v setfacl >/dev/null; then
    sudo setfacl -R -x u:eggkeep "$models" 2>/dev/null || true
  fi
done
sudo apparmor_parser -R /etc/apparmor.d/eggkeep-agent /etc/apparmor.d/eggkeep-tpm-provider /etc/apparmor.d/eggkeep-kpxc-bridge /etc/apparmor.d/eggkeep-face-helper /etc/apparmor.d/eggkeep-face-enrol 2>/dev/null || true
sudo rm -f /usr/lib/x86_64-linux-gnu/security/pam_eggkeep.so \
  /usr/libexec/eggkeep/eggkeep-agent /usr/libexec/eggkeep/eggkeep-tpm-provider \
  /usr/libexec/eggkeep/eggkeep-face-helper /etc/apparmor.d/eggkeep-face-helper \
  /usr/libexec/eggkeep/eggkeep-kpxc-bridge /etc/apparmor.d/eggkeep-kpxc-bridge \
  /etc/polkit-1/rules.d/52-eggkeep-kpxc-bridge.rules \
  /usr/lib/systemd/system/eggkeep-kpxc-bridge@.socket /usr/lib/systemd/system/eggkeep-kpxc-bridge@.service \
  /etc/apparmor.d/eggkeep-face-enrol \
  /usr/lib/systemd/system/eggkeep-face.socket /usr/lib/systemd/system/eggkeep-face@.service \
  /usr/lib/systemd/system/eggkeep-face-enrol.socket /usr/lib/systemd/system/eggkeep-face-enrol@.service \
  /usr/bin/eggkeep-ctl /etc/xdg/autostart/eggkeep-notify.desktop \
  /usr/share/dbus-1/system.d/io.github.Eggkeep.Agent1.conf \
  /usr/share/dbus-1/system-services/io.github.Eggkeep.Agent1.service \
  /etc/apparmor.d/eggkeep-agent /etc/apparmor.d/eggkeep-tpm-provider \
  /etc/polkit-1/rules.d/50-eggkeep-agent.rules \
  /usr/share/polkit-1/actions/io.github.Eggkeep.policy \
  /usr/lib/systemd/system/eggkeep-agent.service /usr/lib/systemd/system/eggkeep-tpm-provider.service
sudo rmdir /usr/libexec/eggkeep 2>/dev/null || true
sudo systemctl daemon-reload
sudo systemctl reload dbus
if [[ $purge == yes ]]; then
  sudo rm -rf /var/lib/eggkeep
  echo "deleted /var/lib/eggkeep"
fi
echo "Eggkeep is removed. The system users eggkeep and eggkeep-tpm stay; userdel removes them."
