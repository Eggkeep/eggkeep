#!/usr/bin/env bash
# Tests of linuxhello-chrome, the command of the package linuxhello-passkeys that tells Google Chrome to
# leave new passkeys to Linux Hello. Runs on files in a temporary directory, as any user, without Chrome.
#
#   packaging/deb/test-linuxhello-chrome.sh
# shellcheck disable=SC2016 # the checks are strings run by eval
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
dir="$(mktemp -d)"; trap 'rm -rf "$dir"' EXIT
export LH_CHROME_POLICIES="$dir/policies/managed"
cmd="$here/linuxhello-chrome"; ours="$LH_CHROME_POLICIES/linuxhello-passkeys.json"; theirs="$LH_CHROME_POLICIES/company.json"
pass=0; fail=0
check() { if eval "$2" >/dev/null 2>&1; then pass=$((pass + 1)); echo "ok   $1"; else fail=$((fail + 1)); echo "FAIL $1: $2"; fi; }
reset() { rm -rf "$dir/policies"; }
company() { mkdir -p "$LH_CHROME_POLICIES"; printf '%s\n' "$1" > "$theirs"; cp "$theirs" "$dir/before"; }
says() { grep -qF -- "$1" "$dir/said"; }

reset
check "status says that Chrome may save passkeys at first" '"$cmd" status > "$dir/said" && says "Chrome may save new passkeys itself"'
check "nothing is written before enable" '[ ! -e "$dir/policies" ]'
check "disable without enable succeeds and writes nothing" '"$cmd" disable && [ ! -e "$dir/policies" ]'

# A strict umask must not make a file that Chrome, which runs as the person, cannot read.
check "enable succeeds" '(umask 077; "$cmd" enable > "$dir/said")'
check "enable writes the one policy, as valid JSON" '[ "$(jq -c . "$ours")" = "{\"PasswordManagerPasskeysEnabled\":false}" ]'
check "everybody can read the policy" '[ "$(stat -c %a "$ours")" = 644 ] && [ "$(stat -c %a "$LH_CHROME_POLICIES")" = 755 ] && [ "$(stat -c %a "$dir/policies")" = 755 ]'
check "enable leaves no other file behind" '[ "$(ls -A "$LH_CHROME_POLICIES")" = linuxhello-passkeys.json ]'
check "enable says that it is for everybody and that Chrome calls itself managed" 'says "everybody on this computer" && says "managed by your organisation"'
check "enable says that passkeys in Chrome stay, and how to go back" 'says "already in Chrome stay" && says "sudo linuxhello-chrome disable"'
check "status says that Chrome leaves new passkeys to Linux Hello" '"$cmd" status > "$dir/said" && says "Chrome does not save new passkeys"'
cp -p "$ours" "$dir/once"
check "enable twice changes nothing more" '"$cmd" enable && cmp -s "$ours" "$dir/once" && [ "$(stat -c %Y "$ours")" = "$(stat -c %Y "$dir/once")" ]'

company '{"HomepageLocation": "https://example.org"}'
check "disable takes the file away and leaves the other policies" '"$cmd" disable && [ ! -e "$ours" ] && cmp -s "$theirs" "$dir/before"'
check "another policy is not in the way of enable" '"$cmd" enable && [ -f "$ours" ] && cmp -s "$theirs" "$dir/before"'

for value in true false; do
  reset; company "{ \"PasswordManagerPasskeysEnabled\" : $value }"
  check "another file that sets the policy to $value is left alone and named, and nothing is written" \
    '! "$cmd" enable 2> "$dir/said" && says "$theirs" && [ ! -e "$ours" ] && cmp -s "$theirs" "$dir/before"'
  check "status names the other file that sets it to $value" '"$cmd" status > "$dir/said" && says "$theirs"'
  check "disable leaves the other file that sets it to $value" '"$cmd" disable && cmp -s "$theirs" "$dir/before"'
done

reset; "$cmd" enable >/dev/null 2>&1; echo '{"PasswordManagerPasskeysEnabled": false, "BrowserSignin": 0}' > "$ours"; cp "$ours" "$dir/changed"
check "disable leaves a file that somebody changed, and says so" '"$cmd" disable 2> "$dir/said" && cmp -s "$ours" "$dir/changed" && says "$ours"'
check "enable leaves a file that somebody changed" '! "$cmd" enable && cmp -s "$ours" "$dir/changed"'

# Without the test's own folder the command insists on root, before it looks at anything.
if [[ $EUID -ne 0 ]]; then
  check "without root nothing is written" '! env -u LH_CHROME_POLICIES "$cmd" enable 2> "$dir/said" && says "sudo linuxhello-chrome enable"'
fi
check "an unknown word is refused" '! "$cmd" on'

echo "$pass passed, $fail failed"
[[ $fail -eq 0 ]]
