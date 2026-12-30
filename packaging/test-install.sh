#!/usr/bin/env bash
# Tests of install.sh, the one-command installation. Stand-ins for sudo, apt-get, curl, dpkg and the
# setup wizard write down how they were called, so nothing is downloaded, installed or changed. Runs as
# any user but root.
#
#   packaging/test-install.sh
# The checks are strings run by eval, which shellcheck does not read, so it cannot see what they use.
# shellcheck disable=SC2016,SC2034,SC2119,SC2120
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
cmd="$here/install.sh"
dir="$(mktemp -d)"; trap 'rm -rf "$dir"' EXIT
export LH_INSTALL_ROOT="$dir/root" CALLS="$dir/calls" STATE="$dir/state"
pass=0; fail=0
check() { if eval "$2" >"$dir/log" 2>&1; then pass=$((pass + 1)); echo "ok   $1"; else fail=$((fail + 1)); echo "FAIL $1: $2"; fi; }

mkdir "$dir/bin"
stand_in() { { echo '#!/usr/bin/env bash'; cat; } > "$dir/bin/$1"; chmod +x "$dir/bin/$1"; }
stand_in sudo <<'S'
echo "sudo $*" >> "$CALLS"
LH_AS_ROOT=1 "$@"
S
stand_in apt-get <<'S'
[[ ${LH_AS_ROOT:-} == 1 ]] || { echo "apt-get without root" >> "$CALLS"; exit 1; }
[[ $1 != install || -z ${APT_FAILS:-} ]] || exit 100
case "$*" in
  *.deb) [[ -s ${*: -1} ]] || exit 100; echo linuxhello-archive-keyring >> "$STATE" ;;
  *linuxhello-desktop) echo linuxhello >> "$STATE" ;;
  remove*) : > "$STATE" ;;
esac
S
stand_in curl <<'S'
echo "curl $*" >> "$CALLS"
[[ -z ${CURL_FAILS:-} ]] || exit 22
while [[ $1 != -o ]]; do shift; done; echo package > "$2"
S
stand_in dpkg <<'S'
echo "${ARCH:-amd64}"
S
stand_in dpkg-query <<'S'
grep -qx "${*: -1}" "$STATE" && printf installed
S
stand_in linuxhello-face <<'S'
exit "${FACE_FAILS:-0}"
S
stand_in linuxhello-setup <<'S'
echo "wizard root=${LH_AS_ROOT:-no}" >> "$CALLS"
S

# computer <version> [answers]: a supported computer of that Ubuntu release, and what the person types.
computer() {
  rm -rf "$LH_INSTALL_ROOT"; mkdir -p "$LH_INSTALL_ROOT/etc" "$LH_INSTALL_ROOT/dev"
  printf 'ID=ubuntu\nVERSION_ID="%s"\n' "$1" > "$LH_INSTALL_ROOT/etc/os-release"
  : > "$LH_INSTALL_ROOT/dev/tpmrm0"; printf '%s' "${2:-}" > "$LH_INSTALL_ROOT/dev/tty"
  : > "$CALLS"; : > "$STATE"
}
# run <arguments>: the way the site says it, with the script on standard input.
run() {
  env -u DISPLAY -u WAYLAND_DISPLAY ${SCREEN:+WAYLAND_DISPLAY=$SCREEN} PATH="$dir/bin:$PATH" \
    bash -s -- "$@" < "${script:-$cmd}" > "$dir/said" 2>&1
}
says() { grep -qF -- "$1" "$dir/said"; }
untouched() { ! grep -q '^sudo\|^curl' "$CALLS"; }

for release in 24.04:noble 26.04:resolute; do
  suite=${release#*:}
  computer "${release%:*}" $'y\n'
  check "$suite: one yes installs, with the package source of this release first" \
    'run && [[ "$(sed "s# /[^ ]*/# #" "$CALLS")" == "curl --proto =https --tlsv1.2 -fsSL -o linuxhello-archive-keyring.deb https://linuxhello.github.io/linux-hello/apt/linuxhello-archive-keyring_$suite.deb
sudo apt-get install -y linuxhello-archive-keyring.deb
sudo apt-get update
sudo apt-get install -y linuxhello-desktop" ]]'
done
check "it says what it will do and how to remove it" 'says "adds the package source https://linuxhello.github.io/linux-hello/apt/" && says "--remove"'
check "it leaves no downloaded file behind" 'f="$(sed -n "s/.* -o \([^ ]*\) .*/\1/p" "$CALLS")"; [[ -n $f && ! -e $f ]]'
printf 'y\n' > "$LH_INSTALL_ROOT/dev/tty"; : > "$CALLS"
check "a second run downloads no package source again" 'run && ! grep -q "^curl" "$CALLS" && grep -q "install -y linuxhello-desktop" "$CALLS"'

for answer in $'n\n' $'\n' '' $'what\n'; do
  computer 26.04 "$answer"
  check "the answer $(printf %q "$answer") changes nothing" 'run && untouched && says "Nothing was changed"'
done
# Each break of the download: the script must do nothing at all, not the first half.
size="$(stat -c %s "$cmd")"; broke=0
for part in 10 25 40 55 70 85 95 99; do
  computer 26.04 $'y\n'; head -c $((size * part / 100)) "$cmd" > "$dir/part"
  script="$dir/part" run; untouched || broke=1
done
computer 26.04 $'y\n'; head -c $((size - 10)) "$cmd" > "$dir/part"; script="$dir/part" run; untouched || broke=1
check "a download that breaks off runs nothing" '[[ $broke == 0 && "$(tail -c 10 "$cmd")" == "main \"\$@\"" ]]'

stops() { ! run && untouched && says "$1"; }
computer 25.10; check "another Ubuntu release is refused, and named" 'stops "ubuntu 25.10"'
computer 26.04; sed -i s/ubuntu/debian/ "$LH_INSTALL_ROOT/etc/os-release"; check "another system is refused, and named" 'stops "debian 26.04"'
computer 26.04; rm "$LH_INSTALL_ROOT/etc/os-release"; check "a system without a name is refused" 'stops "not Ubuntu"'
computer 26.04; rm "$LH_INSTALL_ROOT/dev/tpmrm0"; check "a computer without a TPM 2.0 is refused, with a hint" 'stops "firmware settings"'
computer 26.04; check "another processor is refused" 'ARCH=arm64 stops amd64'
computer 26.04; rm "$LH_INSTALL_ROOT/dev/tty"; check "without a terminal it stops and names --yes" 'stops "--yes"'
stand_in id <<<'echo 0'
computer 26.04; check "root is refused" 'stops "run it as yourself"'
rm "$dir/bin/id"
computer 26.04; check "an unknown option is refused" '! run --force && untouched && says "--force"'

computer 26.04 $'y\n'
check "a failed download changes nothing" '! CURL_FAILS=1 run && ! grep -q "^sudo" "$CALLS" && says "Nothing was changed"'
computer 26.04 $'y\n'
check "a failed installation is not called installed" '! APT_FAILS=1 SCREEN=w run && ! says "is installed" && ! grep -q wizard "$CALLS"'

computer 26.04; rm "$LH_INSTALL_ROOT/dev/tty"; : > "$LH_INSTALL_ROOT/dev/video0"
check "--yes asks nothing, installs, and leaves Howdy out" 'run --yes && grep -q "linuxhello-desktop" "$CALLS" && ! grep -q linuxhello-face "$CALLS"'
computer 26.04 $'y\ny\n'
check "without a camera nobody is asked about Howdy" 'run && ! says Howdy && ! grep -q linuxhello-face "$CALLS"'
computer 26.04 $'y\nn\n'; : > "$LH_INSTALL_ROOT/dev/video0"
check "with a camera it asks, and a no leaves Howdy out" 'run && says "another project" && ! grep -q linuxhello-face "$CALLS"'
computer 26.04 $'y\ny\n'; : > "$LH_INSTALL_ROOT/dev/video0"
check "a yes installs Howdy with our command" 'run && grep -qx "sudo linuxhello-face install" "$CALLS"'
computer 26.04 $'y\ny\n'; : > "$LH_INSTALL_ROOT/dev/video0"
check "a face that is not ready does not undo the rest" 'FACE_FAILS=1 run && says "The face is not ready" && says "Linux Hello is installed"'

computer 26.04 $'y\n'
check "the wizard opens at the end, as the person and not as root" 'SCREEN=w run && for i in $(seq 50); do grep -q wizard "$CALLS" && break; sleep 0.1; done; [[ "$(tail -1 "$CALLS")" == "wizard root=no" ]]'
computer 26.04 $'y\n'
check "without a screen it says that the wizard comes at the next login" 'run && ! grep -q wizard "$CALLS" && says "next login"'

computer 26.04 $'y\n'; printf 'linuxhello\nlinuxhello-archive-keyring\n' > "$STATE"
check "--remove takes the packages and the package source" 'run --remove && [[ "$(cat "$CALLS")" == "sudo apt-get remove -y linuxhello linuxhello-archive-keyring" ]]'
check "--remove says that PIN and passkeys stay, and how to delete them" 'says "still on the disk" && says "sudo apt purge"'
computer 26.04 $'n\n'; echo linuxhello > "$STATE"
check "--remove asks first" 'run --remove && untouched && says "Nothing was changed"'
computer 26.04; check "--remove without Linux Hello does nothing" 'run --remove && untouched && says "is not installed"'

echo "$pass passed, $fail failed"
[[ $fail -eq 0 ]]
