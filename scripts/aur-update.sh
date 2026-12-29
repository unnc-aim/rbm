#!/usr/bin/env bash
# Bring the AUR package files to a published release: pkgver, the URL of the
# Arch package and its checksum, in packaging/aur/PKGBUILD, and .SRCINFO
# written again from it by makepkg.
#
#   scripts/aur-update.sh <version>
#
# Reads the checksum from the SHA256SUMS of the release, so the package is
# never pointed at one that was not checked. Needs gh, logged in to the
# repository of the release, and makepkg: .SRCINFO is what makepkg prints for
# the PKGBUILD, and is never written by hand. Prints what changed; exits 1
# when the release has no Arch package for x86_64 or the PKGBUILD has moved on.
#
# The upload to the AUR is not done here: it is a git push of this directory
# to aur.archlinux.org, with an AUR account and its SSH key.
set -euo pipefail

raw="${1:?usage: aur-update.sh <version>}"
version="${raw#[vV]}"
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "Error: invalid version '$raw', expect a semantic version like 0.1.2" >&2
  exit 1
fi
command -v makepkg >/dev/null 2>&1 || {
  echo "Error: makepkg is needed to write .SRCINFO (the package base-devel of Arch)" >&2
  exit 1
}

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
DIR="$ROOT/packaging/aur"
PKGBUILD="$DIR/PKGBUILD"
repository="${GITHUB_REPOSITORY:-unnc-aim/rbm}"
asset="rbm-v$version-linux-x64.pkg.tar.zst"

sums="$(mktemp "${TMPDIR:-/tmp}/rbm-sha256sums.XXXXXX")"
trap 'rm -rf -- "$sums"' EXIT
gh release download "v$version" --repo "$repository" --pattern SHA256SUMS --output "$sums" ||
  {
    echo "Error: could not download SHA256SUMS of v$version from $repository" >&2
    exit 1
  }
checksum="$(sed -n "s/^\([0-9a-f]\{64\}\)  $asset\$/\1/p" "$sums")"
if [[ -z "$checksum" ]]; then
  echo "Error: SHA256SUMS of v$version has no line for $asset" >&2
  exit 1
fi

# A line the PKGBUILD has not is a PKGBUILD that moved on, and a failure.
change() {
  local expression="$1" name="$2"
  if ! grep -q -E "$expression" "$PKGBUILD"; then
    echo "Error: $PKGBUILD has no line for the $name" >&2
    exit 1
  fi
  sed -i -E "$expression" "$PKGBUILD"
}

change "s|^pkgver=.*|pkgver=$version|" "version"
# The URL says $pkgver, so the version is written once; the line is checked
# for its shape, not rewritten, unless it still names a version by number.
# The `$pkgver` here is the text of the PKGBUILD, not a value of this script.
# shellcheck disable=SC2016
if ! grep -q -E '^source=\("https://github.com/.*/releases/download/v\$pkgver/rbm-v\$pkgver-linux-x64\.pkg\.tar\.zst"\)$' "$PKGBUILD"; then
  # shellcheck disable=SC2016
  change "s|^source=\(.*\)$|source=(\"https://github.com/$repository/releases/download/v\$pkgver/rbm-v\$pkgver-linux-x64.pkg.tar.zst\")|" "source"
fi
change "s|^sha256sums=\(.*\)$|sha256sums=('$checksum')|" "checksum"

# The same package at a new release is the first packaging of it: pkgrel starts at 1.
change "s|^pkgrel=.*|pkgrel=1|" "release number"
(cd "$DIR" && makepkg --printsrcinfo >.SRCINFO)

echo "packaging/aur is at v$version: $asset"
