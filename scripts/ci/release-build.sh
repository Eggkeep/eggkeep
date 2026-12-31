#!/usr/bin/env bash
# Builds the files of a release. All of Eggkeep has one version and one tag, such as eggkeep-v0.1.0-alpha.1
# (GOVERNANCE.md, Releases). Used by the release workflow; it runs the same way on your own computer, and it
# signs and publishes nothing.
#
#   scripts/ci/release-build.sh packages <tag>     on each supported Ubuntu release: builds and checks its
#                                                  packages and writes release/eggkeep-<version>-ubuntu<release>.tar
#   scripts/ci/release-build.sh bundle <tag>       once, with those files of every release in release/: adds the
#                                                  source archive, the SBOM and SHA256SUMS, and writes dist/
#
# One .tar holds the packages of one Ubuntu release, so that a person downloads one file. The name of a package has
# a ~ in it, which GitHub changes in the names of a release's files; inside the .tar it stays.
#
# Fails closed: a tag that is no eggkeep tag, a version that differs anywhere, a changed tree, a package
# that does not pass its checks, or an Ubuntu release that is missing stops it.
set -euo pipefail
umask 022

die() { echo "release-build: $*" >&2; exit 1; }
what="${1:-}"
tag="${2:-}"
[[ "$what" =~ ^(packages|bundle)$ && -n "$tag" ]] || { sed -n '2,18p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2; }
root="$(git rev-parse --show-toplevel)"
cd "$root"

# The Ubuntu releases a release is for. The bundle needs every one of them.
supported="24.04 26.04"

[[ "$tag" =~ ^eggkeep-v([0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta|rc)\.[0-9]+)?)$ ]] \
  || die "'$tag' is not a release tag such as eggkeep-v0.1.0-alpha.1"
version="${BASH_REMATCH[1]}"
for manifest in Cargo.toml plasma/Cargo.toml; do
  other="$(cargo metadata --manifest-path "$manifest" --format-version 1 --no-deps --locked |
    jq -r --arg v "$version" '.packages[] | select(.version != $v) | "\(.name) \(.version)"')"
  [[ -z "$other" ]] || die "$tag says $version, but in $manifest: $other"
done
[[ -z "$(git status --porcelain --untracked-files=no)" ]] || die "the working tree has changes; a release comes from a clean checkout"
SOURCE_DATE_EPOCH="$(git log -1 --format=%ct)"
export SOURCE_DATE_EPOCH
# The same files give the same archive: fixed order, times and owner.
pack() { tar --sort=name --mtime="@$SOURCE_DATE_EPOCH" --owner=0 --group=0 --numeric-owner -cf "$1" -C "$2" "$3"; }

if [[ "$what" == packages ]]; then
  # shellcheck source=/dev/null
  . /etc/os-release
  [[ " $supported " == *" ${VERSION_ID:-} "* ]] || die "Ubuntu ${VERSION_ID:-?} is not one of: $supported"
  name="eggkeep-$version-ubuntu$VERSION_ID"
  rm -rf "release/$name" "release/$name.tar"
  mkdir -p "release/$name"
  bash packaging/deb/build-debs.sh --release --out "$root/release/$name"
  bash packaging/deb/test-debs.sh "$root/release/$name"
  pack "release/$name.tar" release "$name"
  rm -rf "release/$name"
  echo "Built release/$name.tar"
  exit 0
fi

for tool in jq cargo-cyclonedx sha256sum; do command -v "$tool" >/dev/null || die "$tool is not installed"; done
rm -rf dist
mkdir dist
for release in $supported; do
  file="eggkeep-$version-ubuntu$release.tar"
  [[ -f "release/$file" ]] || die "release/$file is missing"
  # Only the packages of this version and this Ubuntu release, and all of them the same version.
  want="_${version/-/\~}-1~ubuntu${release}_amd64.deb"
  listed="$(tar -tf "release/$file" | grep -v '/$')"
  [[ -n "$listed" && -z "$(grep -vF -- "$want" <<<"$listed")" ]] || die "release/$file holds something else than packages of $version for Ubuntu $release"
  cp "release/$file" dist/
done

# Exactly the tagged commit. The architecture notes are a repository of their own; the commit names their version.
git archive --format=tar.gz --prefix="eggkeep-$version/" -o "dist/eggkeep-$version-source.tar.gz" HEAD

# SBOM: every dependency of every program at the exact version in the two lock files. cargo-cyclonedx writes one
# file per crate; they are put together, and what several use is listed once. Our own crates are named by their folder
# on the computer that built this; that folder says nothing to a reader, so it is left out. cargo-cyclonedx gives every
# file a random serial number. Ours comes from the version and the commit, so that the same source gives the same file.
id="$(printf 'eggkeep %s %s' "$version" "$(git rev-parse HEAD)" | sha256sum)"
serial="urn:uuid:${id:0:8}-${id:8:4}-8${id:13:3}-8${id:17:3}-${id:20:12}" # RFC 9562, version 8: a UUID of one's own making
parts=()
for tree in . plasma; do
  (cd "$tree" && cargo cyclonedx --format json --spec-version 1.5 --all --override-filename "release-sbom")
  while IFS= read -r -d '' f; do parts+=("$f"); done < <(find "$tree" -name release-sbom.json -not -path './plasma/*' -not -path '*/target/*' -print0)
done
[[ ${#parts[@]} -gt 1 ]] || die "no SBOM was made"
jq -s --arg version "$version" --arg root "$root" --arg serial "$serial" '
  .[0] * {
    serialNumber: $serial,
    metadata: (.[0].metadata * {component: {type: "application", "bom-ref": "eggkeep", name: "eggkeep", version: $version, purl: "pkg:github/Eggkeep/eggkeep@\($version)"}}),
    components: ([.[] | .metadata.component, (.components // [])[]] | unique_by(."bom-ref")),
    dependencies: ([.[].dependencies // [] | .[]] | group_by(.ref) | map({ref: .[0].ref, dependsOn: ([.[].dependsOn // [] | .[]] | unique)}))
  } | del(.metadata.component.components)
  | walk(if type == "string" then split($root) | join("/eggkeep") else . end)' "${parts[@]}" > "dist/eggkeep-$version.cdx.json"
rm -f "${parts[@]}"
[[ "$(jq '.components | length' "dist/eggkeep-$version.cdx.json")" -gt 50 ]] || die "the SBOM lists too few parts"
# actions/attest signs an SBOM only with these three (its src/sbom.ts). Said here, a rehearsal finds it too: the signing
# itself runs for a real tag only, and the tag of 0.1.0-alpha.1 failed there.
jq -e '(.bomFormat == "CycloneDX") and (.specVersion | type == "string") and (.serialNumber | test("^urn:uuid:[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$"))' \
  "dist/eggkeep-$version.cdx.json" >/dev/null || die "the SBOM lacks what the signing step asks for"

(cd dist && sha256sum -- * > SHA256SUMS)
echo "Built $tag:"
cat dist/SHA256SUMS
