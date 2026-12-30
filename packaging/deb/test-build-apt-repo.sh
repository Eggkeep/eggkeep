#!/usr/bin/env bash
# Tests of build-apt-repo.sh and build-keyring-deb.sh. Builds repositories from very small packages,
# signs them with keys that are made here and thrown away, and lets apt-get read them, first with the
# bare key and then with the package that brings key and address. Runs as any user, on folders of its
# own: neither the computer's apt and dpkg nor the caller's gpg keys are used. Needs apt, dpkg-dev, gpg
# and gpgv.
#
#   packaging/deb/test-build-apt-repo.sh
# The checks are strings run by eval, which shellcheck does not read, so it cannot see their uses.
# shellcheck disable=SC2016,SC2034
set -uo pipefail
umask 022 # dpkg-deb refuses to build from folders that only their owner can read
here="$(cd "$(dirname "$0")" && pwd)"
cmd="$here/build-apt-repo.sh"
keyring_cmd="$here/build-keyring-deb.sh"
dir="$(mktemp -d)"
export GNUPGHOME="$dir/gnupg"
trap 'gpgconf --kill all 2>/dev/null; rm -rf "$dir"' EXIT
mkdir -m 700 "$GNUPGHOME"
echo "trust-model always" > "$GNUPGHOME/gpg.conf" # else gpg writes about it between the results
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

# --- The package that brings the key and the address ---

name=linuxhello-archive-keyring
root="$dir/root"
key_file="$root/usr/share/keyrings/$name.gpg"
source_file="$root/etc/apt/sources.list.d/linuxhello.sources"
mkdir "$dir/k"
# keyring <version> <suite> <arguments>: builds the package into $dir/k.
keyring() { local version=$1 suite=$2; shift 2; "$keyring_cmd" --version "$version" --suite "$suite" --out "$dir/k" "$@"; }
# in_root <dpkg arguments>: dpkg on a root directory of the test's own, without root rights.
in_root() {
  mkdir -p "$root/var/lib/dpkg/info" "$root/var/lib/dpkg/updates" "$root/var/log"
  touch "$root/var/lib/dpkg/status"
  PATH="$PATH:/usr/sbin:/sbin" dpkg --root="$root" --log="$dir/dpkg.log" --force-not-root --force-script-chrootless "$@"
}
new_root() { rm -rf "$root"; }
# installed_apt <repository> <apt-get arguments>: apt-get with the installed key and address file. Only
# the place is changed, from the site to a folder, because nothing is published.
installed_apt() {
  local repo=$1 suite; shift
  suite="$(sed -n 's/^Suites: //p' "$source_file")"
  cp "$key_file" "$dir/installed.gpg" || return 1
  fresh
  apt "$repo" "$suite" installed "$@"
}
# stopped <words> <arguments of the build>: like refused, for the package with the key.
stopped() {
  local words=$1; shift
  rm -rf "$dir/out"; mkdir "$dir/out"
  ! "$keyring_cmd" --out "$dir/out" "$@" > "$dir/said" 2>&1 && says "$words" && [[ -z "$(ls -A "$dir/out")" ]]
}

for suite in noble resolute; do
  release=24.04; if [[ $suite == resolute ]]; then release=26.04; fi
  new_root
  check "$suite: the package with the key is built" '(umask 077; keyring 1.0 $suite --key "$ours")'
  check "$suite: it installs" 'in_root --install "$dir/k/${name}_1.0-1~ubuntu${release}_all.deb"'
  check "$suite: apt accepts our repository with the installed key" \
    'installed_apt "$dir/repo" update && cp "$key_file" "$dir/installed.gpg" && apt "$dir/repo" $suite installed download linuxhello'
  check "$suite: the address is ours, and the key counts for it only" \
    'grep -qx "URIs: https://linuxhello.github.io/linux-hello/apt/" "$source_file" && grep -qx "Suites: $suite" "$source_file" &&
     grep -qx "Signed-By: /usr/share/keyrings/$name.gpg" "$source_file" && [[ ! -e "$root/etc/apt/trusted.gpg.d" && ! -e "$root/etc/apt/trusted.gpg" ]]'
  # apt reads the file as it is; --print-uris names what it would fetch and uses no network.
  check "$suite: apt understands the address file" \
    'fresh; apt "$dir/repo" $suite ours update; APT_CONFIG="$dir/apt/config" apt-get -o Dir::Etc::sourcelist="$source_file" update --print-uris > "$dir/said" 2>&1 &&
     says "https://linuxhello.github.io/linux-hello/apt/dists/$suite/InRelease" && ! grep -qE "^(W|E|N):" "$dir/said"'
done
check "everybody can read the key and the address" '[[ "$(stat -c %a "$key_file" "$source_file" | sort -u)" == 644 ]]'
check "the package holds no secret key" \
  'gpg --batch --list-packets "$key_file" > "$dir/packets" && grep -q "public key packet" "$dir/packets" && ! grep -q "secret" "$dir/packets"'
check "our own repository takes the package with the key" \
  'mkdir "$dir/both" && cp "$dir/n/"*.deb "$dir/k/"*24.04_all.deb "$dir/both" && "$cmd" --key "$ours" --out "$dir/repo-both" noble="$dir/both" &&
   fresh && apt "$dir/repo-both" noble ours update && apt "$dir/repo-both" noble ours download $name'
check "the package with the key is also there under a name without a version" \
  'cmp "$dir/repo-both/${name}_noble.deb" "$dir/k/${name}_1.0-1~ubuntu24.04_all.deb"'
cp "$dir/k/"*24.04_all.deb "$dir/both"; keyring 1.1 noble --key "$ours" >/dev/null; cp "$dir/k/"*1.1*24.04_all.deb "$dir/both"
check "two versions of the package with the key stop the build" 'refused "in two versions" --key "$ours" noble="$dir/both"'

# A new key: theirs plays it here.
new_root
"$cmd" --key "$theirs" --out "$dir/repo-theirs" noble="$dir/n" >/dev/null
keyring 2.0 noble --key "$ours" --key "$theirs" >/dev/null
in_root --install "$dir/k/${name}_1.0-1~ubuntu24.04_all.deb" >/dev/null
check "a repository signed with a key that the package does not hold is refused" '! installed_apt "$dir/repo-theirs" update && says "NO_PUBKEY"'
echo "# mine" >> "$source_file"
check "an upgrade to a package with both keys installs" 'in_root --install "$dir/k/${name}_2.0-1~ubuntu24.04_all.deb"'
check "after it, apt accepts the old key and the new one" 'installed_apt "$dir/repo" update && installed_apt "$dir/repo-theirs" update'
check "an upgrade keeps an address file that was changed" 'grep -qx "# mine" "$source_file"'
rm "$source_file"; keyring 3.0 noble --key "$theirs" >/dev/null
check "an upgrade does not bring back an address file that was deleted" \
  'in_root --install "$dir/k/${name}_3.0-1~ubuntu24.04_all.deb" && [[ ! -e "$source_file" ]]'
check "removing the package and installing it again brings the address back" \
  'in_root --remove $name && in_root --install "$dir/k/${name}_3.0-1~ubuntu24.04_all.deb" && [[ -s "$source_file" && -s "$key_file" ]]'
check "removing the package leaves neither key nor address" 'in_root --remove $name && [[ ! -e "$source_file" && ! -e "$key_file" ]]'

good=(--version 1.0 --suite noble)
check "a short key name builds no key package" 'stopped "full fingerprint" "${good[@]}" --key "${ours: -16}"'
check "no key builds no key package" 'stopped "--key is missing" "${good[@]}"'
check "an unknown key builds no key package" 'stopped "gpg has no key" "${good[@]}" --key 0123456789ABCDEF0123456789ABCDEF01234567'
check "a good key does not carry an unknown one along" \
  'stopped "gpg has no key" "${good[@]}" --key "$ours" --key 0123456789ABCDEF0123456789ABCDEF01234567'
gpg --batch --quiet --pinentry-mode loopback --passphrase '' --quick-add-key "$theirs" ed25519 sign never 2>/dev/null
subkey="$(gpg --batch --with-colons --list-keys "$theirs" | awk -F: '$1 == "fpr" {f = $10} END {print f}')"
check "a subkey's name builds no key package, and the main key is named" \
  '[[ $subkey != "$theirs" ]] && stopped "give the main key, $theirs" "${good[@]}" --key "$subkey"'
gpg --batch --quiet --pinentry-mode loopback --passphrase '' --faked-system-time 20200101T000000 \
  --quick-generate-key "old (test)" ed25519 sign 1d 2>/dev/null
expired="$(gpg --batch --with-colons --list-keys "old (test)" | awk -F: '$1 == "fpr" {print $10; exit}')"
check "an expired key builds no key package" '[[ ${#expired} -eq 40 ]] && stopped "cannot sign" "${good[@]}" --key "$expired"'
gpg --batch --quiet --pinentry-mode loopback --passphrase '' --quick-generate-key "cert (test)" ed25519 cert never 2>/dev/null
cert="$(gpg --batch --with-colons --list-keys "cert (test)" | awk -F: '$1 == "fpr" {print $10; exit}')"
check "a key that is not for signing builds no key package" '[[ ${#cert} -eq 40 ]] && stopped "cannot sign" "${good[@]}" --key "$cert"'
check "a version that is not made of numbers builds no key package" 'stopped "--version needs numbers" --version "1.0~x" --suite noble --key "$ours"'
check "an unknown Ubuntu release builds no key package" 'stopped "unknown suite" --version 1.0 --suite plucky --key "$ours"'
before="$(sha256sum "$dir/k/${name}_1.0-1~ubuntu24.04_all.deb")"
check "a package that is there already is not replaced" \
  '! keyring 1.0 noble --key "$theirs" && [[ "$(sha256sum "$dir/k/${name}_1.0-1~ubuntu24.04_all.deb")" == "$before" ]]'

echo "$pass passed, $fail failed"
[[ $fail -eq 0 ]]
