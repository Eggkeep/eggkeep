#!/usr/bin/env bash
# Turns Linux Hello's .deb files into a signed apt repository: a directory of static files that any web
# server can serve and that apt can install from. It publishes nothing.
#
#   packaging/deb/build-apt-repo.sh --key FINGERPRINT --out DIR SUITE=DIR_WITH_DEBS...
#
#   packaging/deb/build-apt-repo.sh --key 0123...4567 --out dist/apt noble=debs/24.04 resolute=debs/26.04
#
# There is one suite for each Ubuntu release, noble (24.04) and resolute (26.04), because the packages
# link that release's libraries. The key is one that gpg can already sign with; this script never reads,
# makes or copies one. It is named by its full fingerprint, because short key names can be forged.
#
# DIR gets pool/SUITE/ with the packages, and dists/SUITE/ with the index and the signed release file.
# The index is also there under its checksum (by-hash): a cache can serve a new release file next to an
# old index, and apt would then stop with "Hash Sum mismatch". If a suite has the package with the key
# (build-keyring-deb.sh), DIR also gets a copy of it as linuxhello-archive-keyring_SUITE.deb: a computer
# that does not know the repository yet needs an address for it that has no version in it.
#
# Fails closed: DIR must not exist yet, and it appears only when every suite is complete and every
# signature has been checked. A package that was built for another Ubuntu release or processor stops it.
set -euo pipefail
umask 022 # everybody must be able to read what is served, whatever the caller has set

die() { echo "build-apt-repo: $*" >&2; exit 1; }

arch=amd64
key=""
out=""
declare -A debs=() # suite -> directory with its packages
while [[ $# -gt 0 ]]; do
  case "$1" in
    --key) key="${2:?--key needs a fingerprint}"; shift ;;
    --out) out="${2:?--out needs a directory}"; shift ;;
    -h|--help) sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) die "unknown option: $1" ;;
    *=*)
      [[ -z "${debs[${1%%=*}]:-}" ]] || die "the suite ${1%%=*} is given twice"
      debs[${1%%=*}]="${1#*=}" ;;
    *) die "not SUITE=DIR: $1" ;;
  esac
  shift
done

for tool in dpkg-deb dpkg-scanpackages gpg gpgv gzip sha256sum; do
  command -v "$tool" >/dev/null || die "$tool is not installed"
done
[[ "$key" =~ ^[0-9A-Fa-f]{40}$ ]] || die "--key needs the full fingerprint of the signing key, 40 hexadecimal digits"
[[ -n "$out" ]] || die "--out is missing"
[[ ! -e "$out" ]] || die "$out exists already"
[[ ${#debs[@]} -gt 0 ]] || die "no suite given"

# release_of <suite>: the Ubuntu release, as it stands at the end of a package's version.
release_of() {
  case "$1" in
    noble) echo 24.04 ;;
    resolute) echo 26.04 ;;
    *) return 1 ;;
  esac
}

parent="$(dirname "$out")"
[[ -d "$parent" ]] || die "$parent is not a directory"
# Next to the result, so that the last step is a rename and a half-written repository is never seen.
work="$(mktemp -d "$parent/.build-apt-repo.XXXXXX")"
trap 'rm -rf "$work"' EXIT
repo="$work/repo"
mkdir "$repo"

gpg --batch --export "$key" > "$work/key.gpg" 2>/dev/null || true
[[ -s "$work/key.gpg" ]] || die "gpg has no key $key to sign with"

# take <suite> <directory>: checks the packages of a suite and copies them to the pool.
take() {
  local suite=$1 from=$2 release deb name version for_arch file
  release="$(release_of "$suite")" || die "unknown suite: $suite"
  local files=("$from"/*.deb)
  [[ -f "${files[0]}" ]] || die "no .deb file in $from for $suite"
  mkdir -p "$repo/pool/$suite"
  for deb in "${files[@]}"; do
    name="$(dpkg-deb --field "$deb" Package)" || die "$deb is not a package"
    version="$(dpkg-deb --field "$deb" Version)"
    for_arch="$(dpkg-deb --field "$deb" Architecture)"
    [[ "$for_arch" == "$arch" || "$for_arch" == all ]] || die "$deb is for $for_arch, not $arch"
    [[ "$version" == *"~ubuntu$release" ]] || die "$deb has version $version; $suite takes only ~ubuntu$release"
    # The name comes from the package itself, not from the file.
    file="$repo/pool/$suite/${name}_${version//:/%3a}_$for_arch.deb"
    [[ ! -e "$file" ]] || die "$name $version is there twice for $suite"
    install -m644 "$deb" "$file"
    if [[ "$name" == linuxhello-archive-keyring ]]; then
      [[ ! -e "$repo/${name}_$suite.deb" ]] || die "$name is there in two versions for $suite"
      install -m644 "$deb" "$repo/${name}_$suite.deb"
    fi
  done
}

# index <suite>: writes the list of the suite's packages, plain, compressed and under its checksums.
index() {
  local list="dists/$1/main/binary-$arch" file
  mkdir -p "$repo/$list/by-hash/SHA256"
  (cd "$repo" && dpkg-scanpackages --multiversion --arch "$arch" "pool/$1") > "$repo/$list/Packages" 2>"$work/scan" ||
    die "dpkg-scanpackages failed for $1: $(cat "$work/scan")"
  gzip -9 --no-name --keep "$repo/$list/Packages"
  for file in Packages Packages.gz; do
    cp "$repo/$list/$file" "$repo/$list/by-hash/SHA256/$(sha256sum < "$repo/$list/$file" | cut -d' ' -f1)"
  done
}

# release <suite>: writes the release file, which holds the checksums of the lists, and signs it.
release() {
  local dist="$repo/dists/$1" file
  {
    printf 'Origin: Linux Hello\nLabel: Linux Hello\nSuite: %s\nCodename: %s\n' "$1" "$1"
    printf 'Date: %s\n' "$(LC_ALL=C date -u '+%a, %d %b %Y %H:%M:%S UTC')"
    printf 'Architectures: %s\nComponents: main\nAcquire-By-Hash: yes\nSHA256:\n' "$arch"
    for file in "main/binary-$arch/Packages" "main/binary-$arch/Packages.gz"; do
      printf ' %s %s %s\n' "$(sha256sum < "$dist/$file" | cut -d' ' -f1)" "$(stat -c %s "$dist/$file")" "$file"
    done
  } > "$dist/Release"
  # The "!" makes gpg use this very key and not another subkey it prefers.
  gpg --batch --quiet --local-user "$key!" --digest-algo SHA512 --clearsign --output "$dist/InRelease" "$dist/Release" ||
    die "gpg could not sign $1 with $key"
  gpg --batch --quiet --local-user "$key!" --digest-algo SHA512 --armor --detach-sign --output "$dist/Release.gpg" "$dist/Release" ||
    die "gpg could not sign $1 with $key"
  gpgv --quiet --keyring "$work/key.gpg" "$dist/InRelease" 2>"$work/verify" ||
    die "the signature of $1 does not verify: $(cat "$work/verify")"
  gpgv --quiet --keyring "$work/key.gpg" "$dist/Release.gpg" "$dist/Release" 2>"$work/verify" ||
    die "the detached signature of $1 does not verify: $(cat "$work/verify")"
}

for suite in "${!debs[@]}"; do
  take "$suite" "${debs[$suite]}"
  index "$suite"
  release "$suite"
done

find "$repo" -type d -exec chmod 755 {} +
find "$repo" -type f -exec chmod 644 {} +
mv --no-target-directory "$repo" "$out"
echo "$out"
