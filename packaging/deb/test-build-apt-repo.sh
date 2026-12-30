#!/usr/bin/env bash
# Tests of build-apt-repo.sh. Builds repositories from very small packages, signs them with keys that
# are made here and thrown away, and lets apt-get read them. Runs as any user, on folders of its own:
# neither the computer's apt nor the caller's gpg keys are used. Needs apt, dpkg-dev, gpg and gpgv.
#
#   packaging/deb/test-build-apt-repo.sh
# The checks are strings run by eval, which shellcheck does not read, so it cannot see their uses.
# shellcheck disable=SC2016,SC2034
set -uo pipefail
umask 022 # dpkg-deb refuses to build from folders that only their owner can read
here="$(cd "$(dirname "$0")" && pwd)"
cmd="$here/build-apt-repo.sh"
dir="$(mktemp -d)"
export GNUPGHOME="$dir/gnupg"
trap 'gpgconf --kill all 2>/dev/null; rm -rf "$dir"' EXIT
mkdir -m 700 "$GNUPGHOME"
pass=0; fail=0
check() {
  if eval "$2" >"$dir/log" 2>&1; then pass=$((pass + 1)); echo "ok   $1"
  else fail=$((fail + 1)); echo "FAIL $1: $2"; sed 's/^/     /' "$dir/log"; fi
}

# new_key <name>: makes a signing key without a passphrase, writes its public half to <name>.gpg and
# prints its fingerprint.
new_key() {
  gpg --batch --quiet --pinentry-mode loopback --passphrase '' --quick-generate-key "$1 (test)" ed25519 sign never 2>/dev/null
  gpg --batch --export "$1 (test)" > "$dir/$1.gpg"
  gpg --batch --with-colons --list-keys "$1 (test)" | awk -F: '$1 == "fpr" {print $10; exit}'
}

# deb <dir> <package> <version> [architecture]
deb() {
  local tree="$dir/tree"
  rm -rf "$tree"; mkdir -p "$tree/DEBIAN" "$1"
  printf 'Package: %s\nVersion: %s\nArchitecture: %s\nMaintainer: Test <test@example.org>\nDescription: test\n' \
    "$2" "$3" "${4:-amd64}" > "$tree/DEBIAN/control"
  dpkg-deb --root-owner-group --build "$tree" "$1/${2}_${3}_${4:-amd64}.deb" >/dev/null
}

# apt <repository> <suite> <key> <apt-get arguments>: apt-get that knows this one source and nothing
# else. Fails on a warning too, because apt-get update calls some refused sources only a warning.
apt() {
  local repo=$1 suite=$2 key=$3; shift 3
  local a="$dir/apt"
  mkdir -p "$a/etc/apt.conf.d" "$a/etc/preferences.d" "$a/state/lists/partial" "$a/cache/archives/partial" "$a/get"
  : > "$a/status"
  # In a file and not as options: apt-get reads the computer's own settings before its options.
  cat > "$a/config" <<EOF
Dir::Etc "$a/etc";
Dir::Etc::parts "$a/etc/apt.conf.d";
Dir::Etc::sourceparts "/dev/null";
Dir::State "$a/state";
Dir::State::status "$a/status";
Dir::Cache "$a/cache";
APT::Architecture "amd64";
APT::Architectures "amd64";
APT::Sandbox::User "$(id -un)";
EOF
  echo "deb [arch=amd64 signed-by=$dir/$key.gpg] file:$repo $suite main" > "$a/etc/sources.list"
  (cd "$a/get" && LC_ALL=C APT_CONFIG="$a/config" apt-get -q "$@") > "$dir/said" 2>&1
  local code=$?
  cat "$dir/said"
  [[ $code -eq 0 ]] && ! grep -qE '^(W|E|N):' "$dir/said"
}
fresh() { rm -rf "$dir/apt"; }
copy() { rm -rf "$dir/bad"; cp -r "$dir/repo" "$dir/bad"; fresh; }
says() { grep -qiF -- "$1" "$dir/said"; }
# refused <words> <arguments of the build>: the build stops, says why and leaves nothing behind.
refused() {
  local words=$1; shift
  rm -rf "$dir/out"; mkdir "$dir/out"
  ! "$cmd" --out "$dir/out/repo" "$@" > "$dir/said" 2>&1 && says "$words" && [[ -z "$(ls -A "$dir/out")" ]]
}

ours="$(new_key ours)"; theirs="$(new_key theirs)"
old="1.0-1~ubuntu24.04"; new="1.0-1~ubuntu26.04"
deb "$dir/n" linuxhello "$old"; deb "$dir/n" linuxhello-qml "$old"
deb "$dir/r" linuxhello "$new"; deb "$dir/r" linuxhello-settings "$new"

check "the test has its two keys" '[[ ${#ours} -eq 40 && ${#theirs} -eq 40 && $ours != "$theirs" ]]'
check "a repository is built for both Ubuntu releases" \
  '(umask 077; "$cmd" --key "$ours" --out "$dir/repo" noble="$dir/n" resolute="$dir/r")'
check "everybody can read what is served" '[[ -z "$(find "$dir/repo" -type f ! -perm 644 -o -type d ! -perm 755)" ]]'
check "only the public files are in it, no key" '[[ "$(ls -A "$dir/repo" | tr "\n" " ")" == "dists pool " ]]'

for suite in noble resolute; do
  version=$old; other=linuxhello-settings
  if [[ $suite == resolute ]]; then version=$new; other=linuxhello-qml; fi
  fresh
  check "$suite: apt updates without a warning" 'apt "$dir/repo" $suite ours update'
  check "$suite: apt downloads the package of this release" \
    'apt "$dir/repo" $suite ours download linuxhello && [[ -f "$dir/apt/get/linuxhello_${version}_amd64.deb" ]]'
  check "$suite: a package only the other release has is not offered" '! apt "$dir/repo" $suite ours download $other && says "Unable to locate package $other"'
  check "$suite: the index is there under its checksum" \
    'f="$dir/repo/dists/$suite/main/binary-amd64"; cmp "$f/Packages.gz" "$f/by-hash/SHA256/$(sha256sum < "$f/Packages.gz" | cut -d" " -f1)"'
  check "$suite: the detached signature is ours too" \
    'gpgv --keyring "$dir/ours.gpg" "$dir/repo/dists/$suite/Release.gpg" "$dir/repo/dists/$suite/Release"'
done

fresh
check "apt refuses a repository signed with another key" '! apt "$dir/repo" noble theirs update && says "NO_PUBKEY"'
copy; rm "$dir/bad/dists/noble/InRelease" "$dir/bad/dists/noble/Release.gpg"
check "apt refuses a repository without a signature" '! apt "$dir/bad" noble ours update && says "not signed"'
copy; sed -i 's/^Suite: noble/Suite: nobel/' "$dir/bad/dists/noble/InRelease"
check "apt refuses a changed release file" '! apt "$dir/bad" noble ours update && says "BADSIG"'
copy
find "$dir/bad/dists/noble/main" -type f -exec sh -c 'printf x >> "$1"' _ {} \;
check "apt refuses a changed index" '! apt "$dir/bad" noble ours update && says "Hash Sum mismatch"'
copy; size="$(stat -c %s "$dir/bad/pool/noble/linuxhello_${old}_amd64.deb")"
printf X | dd of="$dir/bad/pool/noble/linuxhello_${old}_amd64.deb" bs=1 seek=$((size - 1)) conv=notrunc status=none
check "apt refuses a changed package of the same size" \
  'apt "$dir/bad" noble ours update && ! apt "$dir/bad" noble ours download linuxhello && says "Hash Sum mismatch"'

check "a package for another Ubuntu release stops the build" 'refused "takes only ~ubuntu24.04" --key "$ours" noble="$dir/r"'
mkdir "$dir/empty"
check "a suite without packages stops the build" 'refused "no .deb file in" --key "$ours" noble="$dir/n" resolute="$dir/empty"'
check "a directory that is not there stops the build" 'refused "no .deb file in" --key "$ours" noble="$dir/missing"'
check "a suite that nobody knows stops the build" 'refused "unknown suite" --key "$ours" plucky="$dir/n"'
check "a suite given twice stops the build" 'refused "given twice" --key "$ours" noble="$dir/n" noble="$dir/n"'
check "no suite at all stops the build" 'refused "no suite" --key "$ours"'
cp -r "$dir/n" "$dir/twice"; cp "$dir/n/linuxhello_${old}_amd64.deb" "$dir/twice/again.deb"
check "the same package twice stops the build" 'refused "is there twice" --key "$ours" noble="$dir/twice"'
deb "$dir/arm" linuxhello "$old" arm64
check "a package for another processor stops the build" 'refused "is for arm64" --key "$ours" noble="$dir/arm"'
mkdir "$dir/broken"; echo "not a package" > "$dir/broken/linuxhello.deb"
check "a file that is no package stops the build" 'refused "is not a package" --key "$ours" noble="$dir/broken"'
check "a short key name stops the build" 'refused "full fingerprint" --key "${ours: -16}" noble="$dir/n"'
check "no key stops the build" 'refused "full fingerprint" noble="$dir/n"'
check "a key that is not here stops the build" \
  'refused "gpg has no key" --key 0123456789ABCDEF0123456789ABCDEF01234567 noble="$dir/n"'

mkdir "$dir/kept"; echo mine > "$dir/kept/file"
check "an existing output directory is not touched" \
  '! "$cmd" --key "$ours" --out "$dir/kept" noble="$dir/n" && [[ "$(ls -A "$dir/kept")" == file && "$(cat "$dir/kept/file")" == mine ]]'

echo "$pass passed, $fail failed"
[[ $fail -eq 0 ]]
