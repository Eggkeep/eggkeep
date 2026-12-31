#!/usr/bin/env bash
# Prints the tag that a release build is for: the tag that started the workflow, or, in a rehearsal started by hand,
# the tag that the version in Cargo.toml would get.
set -euo pipefail
if [[ "${GITHUB_REF_TYPE:-}" == tag ]]; then
  echo "$GITHUB_REF_NAME"
else
  version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$(git rev-parse --show-toplevel)/Cargo.toml" | head -n 1)"
  [[ -n "$version" ]] || { echo "release-tag: no version in Cargo.toml" >&2; exit 1; }
  echo "eggkeep-v$version"
fi
