#!/usr/bin/env bash
# Tests of the release scripts that need no build: release-tag.sh, release-notes.sh and the checks of release-build.sh.
# It works on a copy of the scripts in a small repository of its own, with stand-ins for cargo.
#
#   scripts/ci/test-release.sh
# shellcheck disable=SC2016,SC2034 # the checks are strings run by eval
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
dir="$(mktemp -d)"; trap 'rm -rf "$dir"' EXIT
unset GITHUB_REF_TYPE GITHUB_REF_NAME
pass=0; fail=0
check() { if eval "$2" >/dev/null 2>&1; then pass=$((pass + 1)); echo "ok   $1"; else fail=$((fail + 1)); echo "FAIL $1: $2"; fi; }

mkdir -p "$dir/repo/scripts/ci" "$dir/repo/plasma" "$dir/repo/packaging" "$dir/bin"
cp "$here"/release-{build,tag,notes}.sh "$dir/repo/scripts/ci/"
cd "$dir/repo" || exit 1
printf '[workspace.package]\nversion = "0.1.0-alpha.1"\n' > Cargo.toml
printf '[workspace]\n' > plasma/Cargo.toml
printf '/dist/\n/release/\n' > .gitignore
# cargo metadata names one package with the version in $VERSION; cargo cyclonedx writes an SBOM with 60 parts.
cat > "$dir/bin/cargo" <<'SH'
#!/bin/sh
case "$1" in
  metadata) echo "{\"packages\":[{\"name\":\"x\",\"version\":\"${VERSION:-0.1.0-alpha.1}\"}]}" ;;
  cyclonedx) jq -n --arg me "$(basename "$PWD")" '{bomFormat:"CycloneDX",specVersion:"1.5",serialNumber:"urn:x",metadata:{component:{type:"application","bom-ref":$me,name:$me}},
    components:[{type:"library","bom-ref":"path+file://\($ENV.PWD)/x",name:"x"},range(60)|{type:"library","bom-ref":"lib\(.)",name:"lib\(.)"}],dependencies:[{ref:$me,dependsOn:["lib1"]},{ref:"lib1",dependsOn:["lib2"]}]}' > release-sbom.json ;;
esac
SH
printf '#!/bin/sh\n' > "$dir/bin/cargo-cyclonedx"; chmod +x "$dir"/bin/*; export PATH="$dir/bin:$PATH"
git init -q . && git add . && git -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false commit -qm x
# packages <Ubuntu release> <version in the names> <release in the names>
packages() {
  local d="eggkeep-0.1.0-alpha.1-ubuntu$1"
  rm -rf "$dir/p"; mkdir -p "$dir/p/$d" release
  touch "$dir/p/$d/eggkeep_$2-1~ubuntu$3_amd64.deb" "$dir/p/$d/libpam-eggkeep_$2-1~ubuntu$3_amd64.deb"
  tar -C "$dir/p" -cf "release/$d.tar" "$d"
}
tag=eggkeep-v0.1.0-alpha.1
build() { scripts/ci/release-build.sh "$@"; }

check "a rehearsal uses the version of Cargo.toml" '[ "$(scripts/ci/release-tag.sh)" = $tag ]'
check "a tag that started the workflow is used as it is" '[ "$(GITHUB_REF_TYPE=tag GITHUB_REF_NAME=eggkeep-v9.9.9 scripts/ci/release-tag.sh)" = eggkeep-v9.9.9 ]'
packages 24.04 '0.1.0~alpha.1' 24.04; packages 26.04 '0.1.0~alpha.1' 26.04
check "the bundle has the packages, the source, the SBOM and the checksums" 'build bundle $tag && [ "$(ls dist | tr "\n" " ")" = "SHA256SUMS eggkeep-0.1.0-alpha.1-source.tar.gz eggkeep-0.1.0-alpha.1-ubuntu24.04.tar eggkeep-0.1.0-alpha.1-ubuntu26.04.tar eggkeep-0.1.0-alpha.1.cdx.json " ]'
check "every file is in the checksums" '(cd dist && sha256sum --check --strict SHA256SUMS) && [ "$(wc -l < dist/SHA256SUMS)" = 4 ]'
check "the SBOM names Eggkeep and lists each part once" '[ "$(jq -r ".metadata.component.name, (.components|length), ([.components[].\"bom-ref\"]|unique|length), ([.dependencies[]|select(.ref==\"lib1\")]|length)" dist/*.cdx.json | tr "\n" " ")" = "eggkeep 64 64 1 " ]'
check "and says nothing about the folder it was built in" '! grep -q "$dir" dist/*.cdx.json && grep -q "path+file:///eggkeep/" dist/*.cdx.json'
check "the SBOM has what the signing step asks for: a format, a version of it and a serial number" 'jq -e ".bomFormat and .specVersion and (.serialNumber|startswith(\"urn:uuid:\")) and .serialNumber != \"urn:x\"" dist/*.cdx.json'
check "nothing is left in the tree" '[ -z "$(git status --porcelain)" ]'
check "a second build gives the same files" 'a=$(cat dist/SHA256SUMS) && build bundle $tag && [ "$a" = "$(cat dist/SHA256SUMS)" ]'
for bad in agent-v0.1.0 v0.1.0 eggkeep-v0.1 eggkeep-v0.1.0-alpha 'eggkeep-v0.1.0-alpha.1;x' eggkeep-v0.1.0-alpha.1-2; do
  check "the tag $bad is refused" '! build bundle "$bad"'
done
check "a tag that says another version than the manifests is refused" '! VERSION=0.1.0-alpha.2 build bundle $tag'
packages 26.04 '0.1.0~alpha.2' 26.04
check "packages of another version are refused" '! build bundle $tag'
packages 26.04 '0.1.0~alpha.1' 24.04
check "packages for another Ubuntu release are refused" '! build bundle $tag'
rm release/*26.04.tar
check "a release without one of the Ubuntu releases is refused" '! build bundle $tag'
packages 26.04 '0.1.0~alpha.1' 26.04; echo >> Cargo.toml
check "a changed tree is refused" '! build bundle $tag'
check "the text of the page names the version and the guide of that tag" 'scripts/ci/release-notes.sh $tag | grep -q "tar -xf eggkeep-0.1.0-alpha.1-ubuntu26.04.tar" && scripts/ci/release-notes.sh $tag | grep -q "blob/$tag/docs/testers.md"'
check "the text of the page says which gh is needed and what the checksum does not prove" 'scripts/ci/release-notes.sh $tag | grep "version 2.49 or newer" | grep -q "not who made it"'
check "and is made for nothing but a release tag" '! scripts/ci/release-notes.sh "eggkeep-v1\$(id)"'

echo "$pass passed, $fail failed"
[[ $fail -eq 0 ]]
