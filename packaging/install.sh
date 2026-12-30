#!/usr/bin/env bash
# Installs Linux Hello with apt from the project's own package repository, or removes it again. Meant to
# be run with one line from the project's site. Nothing is published yet, so that line does not work today.
#
#   curl -fsSL https://linuxhello.github.io/linux-hello/install.sh | bash
#   curl -fsSL https://linuxhello.github.io/linux-hello/install.sh | bash -s -- --remove
#
#   --yes      do not ask; turns Linux Hello on everywhere it can be, and does not install Howdy
#   --remove   take Linux Hello and its package source away; the PIN and the passkeys stay on the disk
#
# It holds no installation logic of its own. By hand it is the same as:
#
#   curl -fLO https://linuxhello.github.io/linux-hello/apt/linuxhello-archive-keyring_resolute.deb
#   sudo apt install ./linuxhello-archive-keyring_resolute.deb
#   sudo apt update
#   sudo apt install linuxhello-desktop
#
# (noble in place of resolute on Ubuntu 24.04.) Run it as yourself: it calls sudo for the steps that need
# it, and opens the setup wizard as you.
#
# Everything is in functions, and the last line calls the first one: when the download breaks off in the
# middle, bash has nothing to run.
set -euo pipefail

SITE=https://linuxhello.github.io/linux-hello
KEYRING=linuxhello-archive-keyring
# Only for the test: a directory in place of /.
ROOT="${LH_INSTALL_ROOT:-}"

say() { printf '%s\n' "$*"; }
die() { printf 'Linux Hello: %s\n' "$*" >&2; exit 1; }

# The script itself comes in on standard input, so questions and the programs it starts use the terminal.
ask() {
  local answer=
  [[ $yes == no ]] || return 0
  printf '%s [y/N] ' "$1"
  read -r answer <&3 || true
  [[ $answer == [yY] || $answer == [yY][eE][sS] ]]
}
as_root() { sudo "$@" <&3; }

# The suite of this Ubuntu release. Stops on a computer that Linux Hello cannot run on.
supported_suite() {
  local id version
  [[ -r $ROOT/etc/os-release ]] || die "this is not Ubuntu 24.04 or 26.04, the systems it runs on"
  id="$(sed -n 's/^ID=//p' "$ROOT/etc/os-release" | tr -d '"')"
  version="$(sed -n 's/^VERSION_ID=//p' "$ROOT/etc/os-release" | tr -d '"')"
  case "$id $version" in
    "ubuntu 24.04") suite=noble ;;
    "ubuntu 26.04") suite=resolute ;;
    *) die "this is ${id:-an unknown system} ${version:-}, and it runs on Ubuntu 24.04 and 26.04 only" ;;
  esac
  [[ "$(dpkg --print-architecture)" == amd64 ]] || die "it runs on 64-bit Intel and AMD processors (amd64) only"
  [[ -e $ROOT/dev/tpmrm0 ]] ||
    die "this computer shows no TPM 2.0, the security chip that keeps your keys. It may be switched off in the computer's firmware settings (BIOS)"
}

is_installed() { [[ "$(dpkg-query -W -f '${db:Status-Status}' "$1" 2>/dev/null)" == installed ]]; }

install_all() {
  local suite=
  supported_suite
  say "This installs Linux Hello, sign-in with a PIN, a finger or your face, on this computer:"
  say "  1. it adds the package source $SITE/apt/ and its key;"
  say "  2. it installs the package linuxhello-desktop with apt, which asks where to use Linux Hello."
  say "Your account password keeps working. Linux Hello is an early version that nobody has audited."
  [[ "${XDG_CURRENT_DESKTOP:-}" == *KDE* ]] || say "It is made for the KDE Plasma desktop, which does not seem to run here."
  ask "Install it?" || { say "Nothing was changed."; return 0; }

  if ! is_installed "$KEYRING"; then
    curl --proto '=https' --tlsv1.2 -fsSL -o "$work/$KEYRING.deb" "$SITE/apt/${KEYRING}_$suite.deb" ||
      die "the package source could not be downloaded. Nothing was changed."
    as_root apt-get install -y "$work/$KEYRING.deb"
  fi
  as_root apt-get update
  as_root apt-get install -y linuxhello-desktop

  # linuxhello-face looks for an infrared camera itself, and stops before it downloads anything if there
  # is none. Without any camera the question would make no sense.
  if [[ $yes == no ]] && compgen -G "$ROOT/dev/video*" >/dev/null && ! is_installed howdy; then
    say "To recognise your face, Linux Hello needs an infrared camera and Howdy, another project's program."
    say "Installing Howdy takes several minutes and downloads more code that Linux Hello does not check."
    if ask "Install Howdy too?"; then
      as_root linuxhello-face install || say "The face is not ready; the reason is above. The PIN and the finger work without it."
    fi
  fi

  say "Linux Hello is installed. Remove it with: curl -fsSL $SITE/install.sh | bash -s -- --remove"
  if [[ -n "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]] && command -v linuxhello-setup >/dev/null; then
    say "The window that opens now leads you through the PIN, a finger and your face."
    linuxhello-setup </dev/null >/dev/null 2>&1 &
  else
    say "At your next login a window leads you through the PIN, a finger and your face."
  fi
}

remove_all() {
  local package there=()
  for package in linuxhello "$KEYRING"; do
    if is_installed "$package"; then there+=("$package"); fi
  done
  if [[ ${#there[@]} -eq 0 ]]; then say "Linux Hello is not installed."; return 0; fi
  say "This removes Linux Hello and its package source. You then sign in with your account password only."
  ask "Remove it?" || { say "Nothing was changed."; return 0; }
  as_root apt-get remove -y "${there[@]}"
  say "Linux Hello is removed. Your PIN record and your passkeys are still on the disk, for a later installation."
  say "To delete them for good: sudo apt purge 'linuxhello*' libpam-linuxhello"
}

main() {
  local what=install_all
  yes=no
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --yes) yes=yes ;;
      --remove) what=remove_all ;;
      *) die "unknown option: $1 (there are --yes and --remove)" ;;
    esac
    shift
  done
  [[ $(id -u) -ne 0 ]] || die "run it as yourself, without sudo; it asks for your password when it needs it"
  local tool
  for tool in apt-get curl dpkg dpkg-query sudo; do
    command -v "$tool" >/dev/null || die "$tool is not installed"
  done
  if [[ $yes == yes ]]; then exec 3</dev/null
  elif ! { exec 3<"$ROOT/dev/tty"; } 2>/dev/null; then die "there is no terminal to ask you in; add --yes to go on without questions"; fi
  # apt reads the downloaded package as a user of its own, so the folder is open to read.
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' EXIT
  chmod 755 "$work"
  "$what"
}

main "$@"
