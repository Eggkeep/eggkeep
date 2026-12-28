#!/usr/bin/env bash
# Tests of linuxhello-face, the command of the package linuxhello that makes the face ready where Howdy is
# installed (#773), or installs Howdy when asked (#784). Runs in a temporary directory as any user: LH_FACE_ROOT and LH_FACE_HELPER point the
# command there, and stand-ins for systemctl, pam-auth-update, dpkg and apt come first in PATH. Needs bash and awk.
#
#   packaging/deb/test-linuxhello-face.sh
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
dir="$(mktemp -d)"; trap 'rm -rf "$dir"' EXIT
mkdir "$dir/bin"
export LH_FACE_ROOT="$dir/root" LH_FACE_HELPER="$dir/bin/helper" LH_FACE_APT_HELPER="$dir/bin/apt-helper" PATH="$dir/bin:$PATH"
cmd="$here/linuxhello-face"
pass=0; fail=0
check() { if eval "$2"; then pass=$((pass + 1)); echo "ok   $1"; else fail=$((fail + 1)); echo "FAIL $1: $2"; fi; }

# A camera is a file that holds its formats; the helper answers 0 for GREY alone, 4 for GREY
# among others, 1 for others, 2 for none.
cat > "$dir/bin/helper" <<'SH'
#!/bin/sh
[ "$1" = infrared ] && [ -s "$2" ] || exit 2
grep -q GREY "$2" || exit 1
! grep -q YUYV "$2" || exit 4
SH
# The sockets are on while the file "on" exists.
cat > "$dir/bin/systemctl" <<'SH'
#!/bin/sh
case "$1" in enable) : > "$LH_FACE_ROOT/on" ;; disable) rm -f "$LH_FACE_ROOT/on" ;; is-enabled) [ -e "$LH_FACE_ROOT/on" ] ;; esac
SH
cat > "$dir/bin/pam-auth-update" <<'SH'
#!/bin/sh
f="$LH_FACE_ROOT/etc/pam.d/common-auth"
[ ! -e "$LH_FACE_ROOT/edited-by-hand" ] || exit 0
sed -i /pam_howdy/d "$f"
[ "$1" = --disable ] || sed -i '1i auth [success=2 default=ignore] /lib/security/howdy/pam_howdy.so' "$f"
SH
# The state of a package is in the file dpkg/<package>; without one dpkg does not know the package.
cat > "$dir/bin/dpkg-query" <<'SH'
#!/bin/sh
for package; do :; done
cat "$LH_FACE_ROOT/dpkg/$package" 2>/dev/null
SH
cat > "$dir/bin/dpkg" <<'SH'
#!/bin/sh
cat "$LH_FACE_ROOT/architecture" 2>/dev/null || echo amd64
SH
# download-file <address> <file> <checksum>: "delivers" a good file, or another one while "tampered" exists.
# It passes the other one on as well, so that the command's own check is what the test sees.
cat > "$dir/bin/apt-helper" <<'SH'
#!/bin/sh
echo "$2 $4" >> "$LH_FACE_ROOT/downloads"
[ ! -e "$LH_FACE_ROOT/offline" ] || exit 100
if [ -e "$LH_FACE_ROOT/tampered" ]; then echo tampered > "$3"; else echo good > "$3"; fi
SH
# The checksum of the good file is the one the command asks for.
cat > "$dir/bin/sha256sum" <<'SH'
#!/bin/sh
read -r sum file
[ "$(cat "$file")" = good ] && [ "SHA256:$sum" = "$(sed -n '$s/.* //p' "$LH_FACE_ROOT/downloads")" ]
SH
# Installs what the function howdy below made and left in "new", and fails half way while "breaks" exists.
cat > "$dir/bin/apt-get" <<'SH'
#!/bin/sh
for file; do :; done
echo "$(cat "$file")" >> "$LH_FACE_ROOT/installs"
echo "warning: a page of compiler output"
cp -a "$LH_FACE_ROOT/new/." "$LH_FACE_ROOT/"
if [ -e "$LH_FACE_ROOT/breaks" ]; then echo half-configured > "$LH_FACE_ROOT/dpkg/howdy"; exit 100; fi
echo installed > "$LH_FACE_ROOT/dpkg/howdy"
SH
chmod +x "$dir"/bin/*

config="$LH_FACE_ROOT/etc/howdy/config.ini"
auth="$LH_FACE_ROOT/etc/pam.d/common-auth"
data="$LH_FACE_ROOT/etc/howdy/dlib-data"
howdy() {
  mkdir -p "$LH_FACE_ROOT/lib/security/howdy" "$LH_FACE_ROOT/etc/howdy/dlib-data" "$LH_FACE_ROOT/usr/share/pam-configs"
  : > "$LH_FACE_ROOT/lib/security/howdy/compare.py"; : > "$LH_FACE_ROOT/usr/share/pam-configs/howdy"
  printf '[core]\ndevice_path = untouched\n[video]\n# The camera\ndevice_path = none\ntimeout = 4\n' > "$config"
  # Howdy's script for its data: fails while the file "offline" exists, and counts its runs.
  cat > "$data/install.sh" <<'SH'
echo run >> runs; [ ! -e "$LH_FACE_ROOT/offline" ] || exit 1
echo x > shape_predictor_5_face_landmarks.dat; echo x > dlib_face_recognition_resnet_model_v1.dat
SH
  sed -i '1i auth [success=2 default=ignore] /lib/security/howdy/pam_howdy.so' "$auth"
}
reset() {
  rm -rf "$LH_FACE_ROOT"; mkdir -p "$LH_FACE_ROOT/etc/pam.d" "$LH_FACE_ROOT/dev/v4l/by-path" "$LH_FACE_ROOT/dpkg"
  echo 'auth [success=1 default=ignore] pam_unix.so nullok' > "$auth"
  echo YUYV > "$LH_FACE_ROOT/dev/video0"; echo GREY > "$LH_FACE_ROOT/dev/video2"
}
# Howdy's files wait in "new", where only the stand-in for apt-get finds them.
howdy_to_install() {
  howdy; mkdir -p "$LH_FACE_ROOT/new/lib" "$LH_FACE_ROOT/new/etc" "$LH_FACE_ROOT/var/log"
  mv "$LH_FACE_ROOT/lib/security" "$LH_FACE_ROOT/new/lib/"; mv "$LH_FACE_ROOT/etc/howdy" "$LH_FACE_ROOT/new/etc/"
}
install_howdy() { "$cmd" install > "$dir/out" 2>&1; code=$?; }
downloaded() { [[ -e $LH_FACE_ROOT/downloads ]]; }
apt_ran() { [[ -e $LH_FACE_ROOT/installs ]]; }
camera() { sed -n '/^\[video\]/,$s/^device_path = //p' "$config"; }
on() { [[ -e $LH_FACE_ROOT/on ]]; }

reset
"$cmd" auto > "$dir/out" 2>&1
check "auto does nothing and says nothing without Howdy" '! on && [ ! -s "$dir/out" ] && [ ! -e "$LH_FACE_ROOT/var" ]'
"$cmd" enable > "$dir/out" 2>&1; code=$?
check "enable without Howdy fails and says what to install" '[ $code -ne 0 ] && grep -q "Howdy is not installed" "$dir/out" && ! on'
check "status without Howdy says so" 'grep -q "Howdy .*not installed" <<<"$("$cmd" status)"'

howdy
"$cmd" auto > "$dir/out" 2>&1
check "with Howdy the infrared camera is chosen, not the first one" '[ "$(camera)" = "$LH_FACE_ROOT/dev/video2" ]'
check "no other line of Howdy's settings changes" '[ "$(grep -c . "$config")" = 6 ] && grep -qx "device_path = untouched" "$config" && grep -qx "timeout = 4" "$config"'
check "Howdy no longer signs anyone in by itself" '! grep -q pam_howdy "$auth" && grep -q pam_unix "$auth"'
check "the face service is on" on
check "Howdy's data are fetched with its own script" '[ -s "$data/shape_predictor_5_face_landmarks.dat" ]'
check "status shows all five" '[ "$("$cmd" status | grep -Ec "installed$|, infrared$|data +there$|only Linux Hello|service   on$")" = 5 ]'

"$cmd" disable > /dev/null
"$cmd" auto > "$dir/out" 2>&1
check "auto leaves off what disable switched off" '! on && [ ! -s "$dir/out" ]'
check "disable does not hand sign-in back to Howdy" '! grep -q pam_howdy "$auth"'
"$cmd" enable > /dev/null
check "enable switches it on again" on
check "data that are there are not fetched again" '[ "$(grep -c run "$data/runs")" = 1 ]'
rm "$LH_FACE_ROOT/on"; "$cmd" auto > /dev/null
check "auto leaves off what systemctl switched off" '! on'

"$cmd" enable > /dev/null
sed -i '1i auth [success=2 default=ignore] /lib/security/howdy/pam_howdy.so' "$auth"; "$cmd" auto > /dev/null
check "auto takes Howdy's line out again after Howdy was installed again" '! grep -q pam_howdy "$auth"'
"$cmd" restore > /dev/null
check "restore gives Howdy its line back" 'grep -q pam_howdy "$auth"'
"$cmd" restore > "$dir/out"
check "restore a second time changes nothing" '[ ! -s "$dir/out" ] && [ "$(grep -c pam_howdy "$auth")" = 1 ]'

reset; howdy; sed -i /pam_howdy/d "$auth"
"$cmd" enable > /dev/null; "$cmd" restore > /dev/null
check "restore does not add Howdy where it was not" '! grep -q pam_howdy "$auth"'

reset; howdy; ln -s ../../video2 "$LH_FACE_ROOT/dev/v4l/by-path/pci-ir"
"$cmd" enable > /dev/null
check "a name that stays the same is preferred" '[ "$(camera)" = "$LH_FACE_ROOT/dev/v4l/by-path/pci-ir" ]'

# The camera chip of a laptop comes first and offers everything; the infrared camera is on USB (#784).
reset; howdy; printf 'GREY\nYUYV\n' > "$LH_FACE_ROOT/dev/video0"; ln -s ../../video0 "$LH_FACE_ROOT/dev/v4l/by-path/pci-chip"
ln -s ../../video2 "$LH_FACE_ROOT/dev/v4l/by-path/pci-usb-ir"
"$cmd" enable > /dev/null
check "a camera with nothing but grey is preferred to one that offers grey too" '[ "$(camera)" = "$LH_FACE_ROOT/dev/v4l/by-path/pci-usb-ir" ]'

reset; howdy; rm "$LH_FACE_ROOT/dev/video2"; printf 'GREY\nYUYV\n' | tee "$LH_FACE_ROOT/dev/video0" > "$LH_FACE_ROOT/dev/video3"
ln -s ../../video0 "$LH_FACE_ROOT/dev/v4l/by-path/pci-chip"; ln -s ../../video3 "$LH_FACE_ROOT/dev/v4l/by-path/pci-0-usb-0"
"$cmd" enable > /dev/null
check "else one on USB that offers grey among others" '[ "$(camera)" = "$LH_FACE_ROOT/dev/v4l/by-path/pci-0-usb-0" ]'
check "status calls it infrared, as a sign-in does" 'grep -q "pci-0-usb-0, infrared" <<<"$("$cmd" status)"'

reset; howdy; rm "$LH_FACE_ROOT/dev/video2"; printf 'GREY\nYUYV\n' > "$LH_FACE_ROOT/dev/video0"
"$cmd" enable > /dev/null 2>&1
check "an entry of the camera chip is never chosen" '[ "$(camera)" = none ]'

reset; howdy; sed -i 's/= none/= \/dev\/mine/' "$config"
"$cmd" enable > /dev/null
check "a camera that was chosen before is kept" '[ "$(camera)" = /dev/mine ]'
check "status says that this camera cannot be read" 'grep -q "/dev/mine, cannot be read" <<<"$("$cmd" status)"'

reset; howdy; rm "$LH_FACE_ROOT/dev/video2"
"$cmd" enable > "$dir/out" 2>&1
check "without an infrared camera none is chosen, and it says so" '[ "$(camera)" = none ] && grep -q "no infrared camera" "$dir/out"'

reset; howdy; : > "$LH_FACE_ROOT/offline"
"$cmd" enable > "$dir/out" 2>&1; code=$?
check "without a network it says so, does not fail and does not call the face ready" '[ $code -eq 0 ] && grep -q "could not be fetched" "$dir/out" && ! grep -q "is ready" "$dir/out" && grep -q "data .*missing" <<<"$("$cmd" status)"'
rm "$LH_FACE_ROOT/offline"; "$cmd" enable > "$dir/out" 2>&1
check "the next enable fetches them" 'grep -q "is ready" "$dir/out"'

reset; howdy; : > "$LH_FACE_ROOT/edited-by-hand"
"$cmd" enable > "$dir/out" 2>&1
check "a sign-in file edited by hand is reported, not changed" 'grep -q pam_howdy "$auth" && grep -q "take the line with pam_howdy out" "$dir/out"'

# linuxhello-face install (#784)
reset; howdy_to_install; rm "$LH_FACE_ROOT/dev/video2"; install_howdy
check "install without an infrared camera downloads nothing" '[ $code -ne 0 ] && ! downloaded && ! apt_ran && grep -q "no infrared camera" "$dir/out"'

reset; howdy_to_install; echo installed > "$LH_FACE_ROOT/dpkg/python3-dlib"; install_howdy
check "install downloads nothing while python3-dlib is there, and names it" '[ $code -ne 0 ] && ! downloaded && grep -q "sudo apt remove python3-dlib" "$dir/out"'

reset; howdy_to_install; echo arm64 > "$LH_FACE_ROOT/architecture"; install_howdy
check "install on another kind of processor downloads nothing" '[ $code -ne 0 ] && ! downloaded && grep -q arm64 "$dir/out"'

reset; howdy_to_install; : > "$LH_FACE_ROOT/tampered"; install_howdy
check "a file with another checksum is not installed" '[ $code -ne 0 ] && downloaded && ! apt_ran && ! on && grep -q "not the file" "$dir/out"'

reset; howdy_to_install; : > "$LH_FACE_ROOT/offline"; install_howdy
check "without a network install says so and installs nothing" '[ $code -ne 0 ] && ! apt_ran && grep -q "could not be downloaded" "$dir/out"'
check "install says that Howdy is another project's program and downloads more, before it downloads" '[ "$(grep -n "another project" "$dir/out" | cut -d: -f1)" -lt "$(grep -n "could not be downloaded" "$dir/out" | cut -d: -f1)" ] && grep -q "downloads more" "$dir/out"'

reset; howdy_to_install; install_howdy
check "install makes the face ready" '[ $code -eq 0 ] && on && [ "$(camera)" = "$LH_FACE_ROOT/dev/video2" ] && grep -q "is ready" "$dir/out"'
check "the output of the build is in the log, not on the screen" '! grep -q compiler "$dir/out" && grep -q compiler "$LH_FACE_ROOT/var/log/linuxhello-howdy-install.log"'
rm "$LH_FACE_ROOT/downloads"; "$cmd" disable > /dev/null; install_howdy
check "install with Howdy there downloads nothing" '[ $code -eq 0 ] && ! downloaded && on'

reset; howdy_to_install; : > "$LH_FACE_ROOT/breaks"; install_howdy
check "an installation of Howdy that failed is not called ready, and the log is named" '[ $code -ne 0 ] && ! on && ! grep -q "is ready" "$dir/out" && grep -q linuxhello-howdy-install.log "$dir/out"'
"$cmd" auto > "$dir/out" 2>&1
check "a half-installed Howdy does not count as installed" '! on && [ ! -s "$dir/out" ] && grep -q "Howdy .*not finished" <<<"$("$cmd" status)"'
"$cmd" enable > "$dir/out" 2>&1; code=$?
check "enable says how to finish a half-installed Howdy" '[ $code -ne 0 ] && ! on && grep -q "sudo linuxhello-face install" "$dir/out"'
rm "$LH_FACE_ROOT/breaks"; install_howdy
check "install finishes a half-installed Howdy" '[ $code -eq 0 ] && on'

echo "$pass passed, $fail failed"
[[ $fail -eq 0 ]]
