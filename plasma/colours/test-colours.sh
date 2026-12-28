#!/usr/bin/env bash
# Tests of linuxhello-colours, in a temporary directory. Needs awk only.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
dir="$(mktemp -d)"; trap 'rm -rf "$dir"' EXIT
mkdir "$dir/config" "$dir/run"
fail=0
check() { if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; fail=1; fi; }
run() { env -i PATH="$PATH" HOME="$dir" XDG_CONFIG_HOME="$dir/config" XDG_RUNTIME_DIR="$dir/run" "$here/linuxhello-colours"; }
out="$dir/run/linuxhello-colours"

run; check "without Plasma's settings there is no file" '[ $? = 0 ] && [ ! -e "$out" ]'
cat > "$dir/config/kdeglobals" <<'KDE'
[Colors:Button]
BackgroundNormal=252,252,252
ForegroundNormal=35,38,41
[Colors:Selection]
BackgroundNormal=61,174,233
ForegroundNormal=255,255,255
[Colors:View]
BackgroundNormal=255,255,255
ForegroundNormal=35,38,41
[Colors:Window]
BackgroundAlternate=1,2,3
BackgroundNormal=239,240,241
ForegroundNormal=35,38,41
[Colors:Window][Inactive]
BackgroundNormal=9,9,9
[General]
ColorScheme=Secret Name
KDE
run
check "the eight colours are written and nothing else" '[ "$(sort "$out" | tr "\n" " ")" = "base=#ffffff button=#fcfcfc buttonText=#232629 highlight=#3daee9 highlightedText=#ffffff text=#232629 window=#eff0f1 windowText=#232629 " ]'
check "only the person may read it" '[ "$(stat -c %a "$out")" = 600 ]'
sed -i 's/^BackgroundNormal=239,240,241/BackgroundNormal=239,240,999/' "$dir/config/kdeglobals"; run
check "a colour that is none takes the old file away" '[ ! -e "$out" ]'
check "no temporary file is left" '[ -z "$(ls -A "$dir/run")" ]'
exit $fail
