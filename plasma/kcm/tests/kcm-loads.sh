#!/usr/bin/env bash
# Builds Linux Hello's System Settings pages and checks what System Settings does with them, without a
# display: kcmshell6 lists each page by its id, no plugin's metadata states an Id (KCoreAddons warns
# about one; the file name is the id), each names the category "Linux Hello" and is found by that name,
# and each page's QML loads with the Agent Link and stays up.
#
#   plasma/kcm/tests/kcm-loads.sh
#
# Needs what build-kcm.sh needs, the Agent Link built by build-plugin.sh, kcmshell6
# (libkf6kcmutils-bin) and KDE's QML modules (qml6-module-org-kde-kcmutils, qml6-module-org-kde-kirigami).
set -uo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
pass=0; fail=0
ok() { pass=$((pass + 1)); echo "ok   $1"; }
bad() { fail=$((fail + 1)); echo "FAIL $1: $2"; }

out=$(bash "$here/build-kcm.sh") || { echo "FAIL the_pages_build"; exit 1; }
ok the_pages_build
plugins="$out/plasma/kcms/systemsettings"
link=$(bash "$here/../linuxhello-plasma/build-plugin.sh" "$@" | tail -1) || { echo "FAIL the_agent_link_builds"; exit 1; }
qml=${link%/io/github/LinuxHello/AgentLink}
export QT_PLUGIN_PATH="$out" QML_IMPORT_PATH="$qml" QT_QPA_PLATFORM=offscreen

listed=$(kcmshell6 --list 2>/dev/null)
category=$(sed -n 's/^X-KDE-System-Settings-Category=//p' "$here/settings-linuxhello.desktop")
# Opens one page for eight seconds; prints what went wrong.
opens() {
  local log status
  log=$(timeout 8 kcmshell6 "$1" 2>&1); status=$?
  [[ $status -eq 124 ]] && ! grep -q -E 'Error loading QML|Could not find|is not installed|is not a type' <<<"$log" && return
  echo "$1: exit $status: $(grep -E 'qml|QML|kcm' <<<"$log" | head -3)"
}
logs=$(mktemp -d); trap 'rm -rf "$logs"' EXIT
unlisted=''; ids=''; elsewhere=''; unfound=''
for description in "$here"/kcm_linuxhello*.json; do
  page=$(basename "$description" .json)
  grep -q "^$page " <<<"$listed" || unlisted+=" $page"
  ! strings "$plugins/$page.so" | grep -q '"Id"' || ids+=" $page"
  grep -q "\"X-KDE-System-Settings-Parent-Category\": \"$category\"" "$description" || elsewhere+=" $page"
  grep -q '"X-KDE-Keywords": "Linux Hello,' "$description" || unfound+=" $page"
  opens "$page" > "$logs/$page" &
done
wait
unopened=$(cat "$logs"/*)
check() { if [[ -z $2 ]]; then ok "$1"; else bad "$1" "$2"; fi; }
check system_settings_lists_every_page "$unlisted"
check no_page_states_an_id "$ids"
check every_page_names_the_category "$elsewhere"
check every_page_is_found_by_the_name_linux_hello "$unfound"
check every_page_opens_and_stays_up "$unopened"

echo "$pass passed, $fail failed"
[[ $fail -eq 0 ]]
