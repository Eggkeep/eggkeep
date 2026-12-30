#!/usr/bin/env bash
# Builds linuxhello-archive-keyring, the package that brings the public key and the address of Linux
# Hello's apt repository to a computer, so that apt accepts the repository build-apt-repo.sh makes
# (ADR-0037, point 5). It publishes nothing.
#
#   packaging/deb/build-keyring-deb.sh --key FINGERPRINT... --version VERSION --suite SUITE --out DIR
#
#   packaging/deb/build-keyring-deb.sh --key 0123...4567 --version 2027.01.15 --suite noble --out debs/24.04
#
# SUITE is the Ubuntu release, noble (24.04) or resolute (26.04): the address names it, so each release
# has a package of its own. FINGERPRINT is the full fingerprint of a main key that gpg knows; only its
# public half is read. To replace a key, give --key twice, for the old and the new one, and publish that
# package before the new key signs anything.
#
# On the computer the key is for this one address only (Signed-By), not for other package sources. The
# address file is written at the first installation. An upgrade leaves it as it is, also when somebody
# deleted it. Removing the package removes it, because without the key every "apt update" would complain.
#
# Fails closed: the package appears in DIR only when it is complete.
set -euo pipefail
umask 022 # dpkg-deb refuses to build from folders that only their owner can read

die() { echo "build-keyring-deb: $*" >&2; exit 1; }

package=linuxhello-archive-keyring
address=https://linuxhello.github.io/linux-hello/apt/
keyring=/usr/share/keyrings/$package.gpg
template=/usr/share/$package/linuxhello.sources
sources=/etc/apt/sources.list.d/linuxhello.sources

keys=()
version=""
suite=""
out=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --key) keys+=("${2:?--key needs a fingerprint}"); shift ;;
    --version) version="${2:?--version needs a version}"; shift ;;
    --suite) suite="${2:?--suite needs an Ubuntu release}"; shift ;;
    --out) out="${2:?--out needs a directory}"; shift ;;
    -h|--help) sed -n '2,19p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown option: $1" ;;
  esac
  shift
done

for tool in dpkg-deb gpg; do
  command -v "$tool" >/dev/null || die "$tool is not installed"
done
case "$suite" in
  noble) release=24.04 ;;
  resolute) release=26.04 ;;
  *) die "unknown suite: ${suite:-none given}" ;;
esac
[[ "$version" =~ ^[0-9]+(\.[0-9]+)*$ ]] || die "--version needs numbers with dots between them, such as 2027.01.15"
[[ -d "$out" ]] || die "--out needs a directory that exists"
[[ ${#keys[@]} -gt 0 ]] || die "--key is missing"
full="$version-1~ubuntu$release"
deb="$out/${package}_${full}_all.deb"
[[ ! -e "$deb" ]] || die "$deb exists already"

# In DIR, so that the last step is a rename and a half-written package is never seen.
work="$(mktemp -d "$out/.build-keyring-deb.XXXXXX")"
trap 'rm -rf "$work"' EXIT
tree="$work/tree"
mkdir -p "$tree/DEBIAN" "$tree$(dirname "$keyring")" "$tree$(dirname "$template")" "$tree/usr/share/doc/$package"

for key in "${keys[@]}"; do
  [[ "$key" =~ ^[0-9A-Fa-f]{40}$ ]] || die "--key needs the full fingerprint of a key, 40 hexadecimal digits"
  gpg --batch --with-colons --list-keys "$key" > "$work/listed" 2>/dev/null || die "gpg has no key $key"
  # gpg finds a key by its subkey too. The main key is what people compare, so only that one is taken.
  main="$(awk -F: '$1 == "fpr" {print $10; exit}' "$work/listed")"
  [[ "$main" == "${key^^}" ]] || die "$key is a subkey; give the main key, $main"
  # Field 12 has a capital S when the key, or a subkey of it, can sign today: not expired, not revoked.
  can="$(awk -F: '$1 == "pub" {print $12; exit}' "$work/listed")"
  [[ "$can" == *S* ]] || die "$key cannot sign: it has expired, was revoked or is not for signing"
  gpg --batch --export-options export-minimal --export "$key" >> "$tree$keyring" || die "gpg could not export $key"
done

cat > "$tree$template" <<EOF
# Linux Hello's packages. The package $package wrote this file and removes it again.
Types: deb
URIs: $address
Suites: $suite
Components: main
Architectures: amd64
Signed-By: $keyring
EOF

cat > "$tree/usr/share/doc/$package/copyright" <<'EOF'
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: linux-hello
Source: https://github.com/LinuxHello/linux-hello

Files: *
Copyright: The Linux Hello contributors
License: LGPL-3.0-or-later
 The full text is in /usr/share/common-licenses/LGPL-3 and, with the GPL-3 it
 builds on, in /usr/share/common-licenses/GPL-3.
EOF

cat > "$tree/DEBIAN/control" <<EOF
Package: $package
Version: $full
Architecture: all
Maintainer: Linux Hello maintainers <https://github.com/LinuxHello/linux-hello/issues>
Section: admin
Priority: optional
Homepage: https://linuxhello.github.io/
Description: key and address of Linux Hello's package repository
 With this package apt installs and updates Linux Hello from the project's own
 package repository. The key counts for that address only.
EOF

# DPKG_ROOT is empty except when dpkg installs into another root directory.
cat > "$tree/DEBIAN/postinst" <<EOF
#!/bin/sh
set -e
# \$2 is the version that was there before. With one, this is an upgrade: the file, or its absence, is
# then the administrator's choice.
if [ "\$1" = configure ] && [ -z "\$2" ] && [ ! -e "\$DPKG_ROOT$sources" ]; then
  mkdir -p "\$DPKG_ROOT$(dirname "$sources")"
  install -m644 "\$DPKG_ROOT$template" "\$DPKG_ROOT$sources"
fi
EOF
cat > "$tree/DEBIAN/prerm" <<EOF
#!/bin/sh
set -e
if [ "\$1" = remove ]; then rm -f "\$DPKG_ROOT$sources"; fi
EOF
chmod 755 "$tree/DEBIAN/postinst" "$tree/DEBIAN/prerm"
(cd "$tree" && find usr -type f -print0 | sort -z | xargs -0 md5sum) > "$tree/DEBIAN/md5sums"

dpkg-deb --root-owner-group -Zxz --build "$tree" "$work/package.deb" >/dev/null || die "dpkg-deb could not build the package"
mv --no-target-directory "$work/package.deb" "$deb"
echo "$deb"
