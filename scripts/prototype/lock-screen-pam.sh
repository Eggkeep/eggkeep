# shellcheck shell=bash
# The PAM files of the Plasma lock screen for scripts/prototype/install.sh --lock-screen and
# uninstall.sh, which source this file (#327). KDE's lock screen asks three PAM services at once:
# "kde" (the password), "kde-fingerprint" and, from Plasma 6.8, "kde-face". Where Plasma has
# "kde-fingerprint" (Plasma 6), Eggkeep asks for the PIN in "kde" and waits for the finger and the
# face in "kde-fingerprint" (crates/pam-eggkeep/pam.d/kde-sensors), whose success opens the screen
# without Enter (ADR-0023, amendment of 2026-12-28; #789). Elsewhere the Agent runs all three in "kde".
# A service that Eggkeep does not use is given a stack that answers "unavailable"
# (crates/pam-eggkeep/pam.d/kde-unavailable), so that KDE's own pam_fprintd and face module do not
# take the reader or the camera from the Agent.
#
# Where the files live can be changed for tests (scripts/ci/test-prototype-lock-screen.sh):
#   EK_PAM_ETC     the administrator's PAM files (/etc/pam.d), which take the place of
#   EK_PAM_VENDOR  the files the distribution ships (/usr/lib/pam.d on Ubuntu 26.04)
#   EK_KSL_GREETER where KDE's lock screen program is (a pattern), to know that it is installed
#   EK_SUDO        the command that runs a change as root ("sudo"; empty in tests)
#   EK_XDG         the system-wide KDE settings (/etc/xdg), where kscreenlockerrc lives
# Every function is idempotent. The marker line "# eggkeep prototype" finds Eggkeep's
# files again; a file that was there before is kept as <file>.eggkeep-orig.

EK_PAM_ETC=${EK_PAM_ETC:-/etc/pam.d}
EK_PAM_VENDOR=${EK_PAM_VENDOR:-/usr/lib/pam.d}
EK_KSL_GREETER=${EK_KSL_GREETER:-/usr/lib/*/libexec/kscreenlocker_greet}
EK_SUDO=${EK_SUDO-sudo}
EK_XDG=${EK_XDG:-/etc/xdg}
EK_PAM_MARK="# eggkeep prototype"
# The services of KDE's lock screen whose own files would claim the reader or the camera.
EK_KDE_BLOCKED=(kde-fingerprint kde-face)

# Runs a command as root, or as it is when EK_SUDO is empty.
ek_root() { if [[ -n "$EK_SUDO" ]]; then "$EK_SUDO" "$@"; else "$@"; fi; }

# Makes sure the administrator's "kde" file exists. Where Plasma ships it only in EK_PAM_VENDOR, it
# is copied there (a file in /etc/pam.d takes the place of the one in /usr/lib/pam.d), and a mark
# <file>.eggkeep-copied, which names the source, tells lock_screen_uninstall to remove the copy
# again. Ubuntu 24.04 ships no "kde" service at all: PAM then uses the service "other" for the lock
# screen, so that file is what is copied there (#748). Fails when Plasma's lock screen is not installed.
lock_screen_prepare_kde() {
  local etc=$EK_PAM_ETC/kde from=$EK_PAM_VENDOR/kde
  [[ -f "$etc" ]] && return 0
  if [[ ! -f "$from" ]]; then
    from=$EK_PAM_ETC/other
    compgen -G "$EK_KSL_GREETER" >/dev/null && [[ -f "$from" ]] || return 1
  fi
  ek_root cp -p "$from" "$etc"
  echo "$from" | ek_root tee "$etc.eggkeep-copied" >/dev/null
  echo "   copied $from to $etc"
}

# Whether KDE's lock screen has a service of its own for a reader: Plasma 6 ships its file, Plasma 5
# neither has the file nor asks the service.
lock_screen_has_sensor_service() { [[ -f "$EK_PAM_VENDOR/kde-fingerprint" ]]; }

# The context of the Eggkeep line in "kde": the PIN alone where the sensors have their own service.
lock_screen_context() { if lock_screen_has_sensor_service; then echo unlock:pin; else echo unlock; fi; }

# Installs each service of EK_KDE_BLOCKED, keeping a file the administrator had there as
# <file>.eggkeep-orig: the stack that waits for a finger or the face (the file $2) as
# kde-fingerprint where the lock screen has that service, and the "unavailable" stack (the file $1)
# otherwise.
lock_screen_install_kde_services() {
  local source says service file
  for service in "${EK_KDE_BLOCKED[@]}"; do
    file=$EK_PAM_ETC/$service
    if [[ -f "$file" ]] && ! grep -qF "$EK_PAM_MARK" "$file" && [[ ! -f "$file.eggkeep-orig" ]]; then
      ek_root cp -p "$file" "$file.eggkeep-orig"
    fi
    if [[ $service == kde-fingerprint ]] && lock_screen_has_sensor_service; then
      source=$2; says="a finger or the face opens the lock screen without Enter"
    else
      source=$1; says="answers \"unavailable\", so only the Agent uses the reader and the camera"
    fi
    ek_root install -m644 "$source" "$file"
    echo "   $file: $says"
  done
}

# The lock screen's setting that shows the question of the password method's PAM modules (#482).
# From Plasma 6.8 KDE's lock screen hides that question unless it is true, and the person sees a
# field named "Password" instead of pam_eggkeep's "PIN (or use the fingerprint sensor or the
# camera, then press Enter):". kscreenlocker's greeter/pamauthenticatormodel.cpp reads it from
# group [UI] of kscreenlockerrc with a plain KConfig open, so the system-wide file under /etc/xdg
# counts, below a user's own ~/.config/kscreenlockerrc. Before 6.8 nothing reads it.
EK_KSL_KEY=ShowPromptInRegularAuthenticator

# Writes the key as true in group [UI] of $EK_XDG/kscreenlockerrc, with the marker line above it,
# so that lock_screen_uninstall finds it again. A value the administrator set there is left as it
# is: a true one already shows the question, and any other is named on standard error.
lock_screen_show_prompt() {
  local file=$EK_XDG/kscreenlockerrc tmp value
  if [[ -f "$file" ]]; then
    value=$(awk -v key="$EK_KSL_KEY" '
      /^\[/ { ui = ($0 == "[UI]") }
      ui && index($0, key) == 1 && substr($0, length(key) + 1) ~ /^[ \t]*=/ {
        v = substr($0, index($0, "=") + 1); gsub(/^[ \t]+|[ \t]+$/, "", v); print "set:" v; exit
      }' "$file")
    if [[ -n "$value" ]]; then
      if grep -qxF "$EK_PAM_MARK" "$file" || [[ ${value#set:} == true ]]; then
        echo "   $file: the lock screen already shows the module's question"
      else
        echo "   $file sets $EK_KSL_KEY=${value#set:}: left as it is, so the lock screen shows \"Password\" and not Eggkeep's question" >&2
      fi
      return 0
    fi
  fi
  tmp=$(mktemp)
  if [[ -f "$file" ]] && grep -qxF "[UI]" "$file"; then
    awk -v mark="$EK_PAM_MARK" -v key="$EK_KSL_KEY" '
      { print } $0 == "[UI]" && !done { print mark; print key "=true"; done = 1 }' "$file" > "$tmp"
  else
    { [[ -f "$file" ]] && cat "$file"; printf '[UI]\n%s\n%s=true\n' "$EK_PAM_MARK" "$EK_KSL_KEY"; } > "$tmp"
  fi
  ek_root mkdir -p "$EK_XDG"
  ek_root install -m644 "$tmp" "$file"
  rm -f "$tmp"
  echo "   $file: $EK_KSL_KEY=true, so the lock screen shows Eggkeep's question (Plasma 6.8 and later)"
}

# Removes what lock_screen_show_prompt wrote: the marker line and the key under it, then a [UI]
# group left without keys, then the file when nothing is left in it.
lock_screen_hide_prompt() {
  local file=$EK_XDG/kscreenlockerrc tmp
  [[ -f "$file" ]] && grep -qxF "$EK_PAM_MARK" "$file" || return 0
  tmp=$(mktemp)
  awk -v mark="$EK_PAM_MARK" -v key="$EK_KSL_KEY" '
    $0 == mark { skip = 1; next }
    skip && index($0, key) == 1 { skip = 0; next }
    { skip = 0; lines[++n] = $0 }
    END {
      for (i = 1; i <= n; i++) {
        if (lines[i] == "[UI]") {
          j = i + 1; while (j <= n && lines[j] ~ /^[ \t]*$/) j++
          if (j > n || lines[j] ~ /^\[/) { i = j - 1; continue }
        }
        print lines[i]
      }
    }' "$file" > "$tmp"
  if grep -q '[^[:space:]]' "$tmp"; then
    ek_root install -m644 "$tmp" "$file"
    echo "removed $EK_KSL_KEY from $file"
  else
    ek_root rm -f "$file"
    echo "removed $file"
  fi
  rm -f "$tmp"
}

# Undoes lock_screen_show_prompt, lock_screen_install_kde_services and lock_screen_prepare_kde. Run it after the Eggkeep
# line is gone from the "kde" file: a copy is removed only when it equals its source again, so
# that a change the administrator made to it is kept.
lock_screen_uninstall() {
  local service file from etc=$EK_PAM_ETC/kde
  lock_screen_hide_prompt
  for service in "${EK_KDE_BLOCKED[@]}"; do
    file=$EK_PAM_ETC/$service
    if [[ ! -f "$file" ]] || ! grep -qF "$EK_PAM_MARK" "$file"; then continue; fi
    if [[ -f "$file.eggkeep-orig" ]]; then
      ek_root mv "$file.eggkeep-orig" "$file"
      echo "gave $file its earlier contents back"
    else
      ek_root rm -f "$file"
      if [[ -f "$EK_PAM_VENDOR/$service" ]]; then
        echo "removed $file (Plasma's $EK_PAM_VENDOR/$service applies again)"
      else
        echo "removed $file"
      fi
    fi
  done
  [[ -f "$etc.eggkeep-copied" ]] || return 0
  from=$(head -n 1 "$etc.eggkeep-copied")
  from=${from:-$EK_PAM_VENDOR/kde} # a mark of an earlier version is empty
  if [[ ! -f "$etc" ]] || cmp -s "$etc" "$from"; then
    ek_root rm -f "$etc" "$etc.eggkeep-copied"
    echo "removed the copy $etc ($from applies again)"
  else
    echo "kept $etc: it differs from $from, so it was changed after the install" >&2
  fi
}
