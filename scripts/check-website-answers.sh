#!/usr/bin/env bash
# Checks that the project's page of questions and answers has an anchor for every answer that Linux Hello's
# windows link to (plasma/linuxhello-plasma/src/answers.rs). It needs the network, so it is no gate: run it
# after a change to that list or to the page.
#
#   scripts/check-website-answers.sh [page.html]   the published page, or a file of it
set -euo pipefail
list="$(cd "$(dirname "$0")/.." && pwd)/plasma/linuxhello-plasma/src/answers.rs"
address=$(sed -n 's/^const PAGE: &str = "\(.*\)";$/\1/p' "$list")
mapfile -t names < <(sed -n '/^const ANSWERS/,/^];/s/^ *"\(.*\)",$/\1/p' "$list")
[[ -n "$address" && ${#names[@]} -gt 0 ]] || { echo "no address or no answers found in $list" >&2; exit 1; }
if [[ $# -gt 0 ]]; then page=$(cat "$1"); else page=$(curl -fsS --max-time 30 "$address"); fi
missing=0
for name in "${names[@]}"; do
  grep -qF "id=\"$name\"" <<<"$page" || { echo "the page has no answer \"$name\"" >&2; missing=1; }
done
[[ $missing -eq 0 ]] && echo "${#names[@]} answers, all on the page"
exit "$missing"
