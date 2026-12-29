#!/usr/bin/env bash
# Rewrite the URLs and the four checksums of Formula/rbm.rb from the
# SHA256SUMS of a published release. The version is not written: Homebrew
# reads it from the first URL.
#
#   scripts/homebrew-formula.sh <version>
#
# The four lines of the formula that name a tarball, its URL and its
# checksum, are found by the order of the platforms: the first is macOS arm64,
# then macOS x64, Linux x64 and Linux arm64, as the formula is written.
# Prints what changed; exits 1 when the release or the formula has not the
# four. Needs gh, logged in to the repository of the release.
# Run by the Homebrew workflow when a release is published.
set -euo pipefail

raw="${1:?usage: homebrew-formula.sh <version>}"
version="${raw#[vV]}"
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "Error: invalid version '$raw', expect a semantic version like 0.1.2" >&2
  exit 1
fi

FORMULA="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)/Formula/rbm.rb"
[[ -f "$FORMULA" ]] || {
  echo "Error: $FORMULA is not there" >&2
  exit 1
}
repository="${GITHUB_REPOSITORY:-unnc-aim/rbm}"

sums="$(mktemp "${TMPDIR:-/tmp}/rbm-sha256sums.XXXXXX")"
trap 'rm -rf -- "$sums"' EXIT
gh release download "v$version" --repo "$repository" --pattern SHA256SUMS --output "$sums" ||
  {
    echo "Error: could not download SHA256SUMS of v$version from $repository" >&2
    exit 1
  }

# The platforms in the order the formula names them.
platforms=(macos-arm64 macos-x64 linux-x64 linux-arm64)

urls=()
checksums=()
for platform in "${platforms[@]}"; do
  asset="rbm-v$version-$platform.tar.gz"
  checksum="$(sed -n "s/^\([0-9a-f]\{64\}\)  $asset\$/\1/p" "$sums")"
  if [[ -z "$checksum" ]]; then
    echo "Error: SHA256SUMS of v$version has no line for $asset" >&2
    exit 1
  fi
  urls+=("https://github.com/$repository/releases/download/v$version/$asset")
  checksums+=("$checksum")
done

# Every line of the formula that names a tarball, in the file's order.
mapfile -t url_lines < <(grep -n -E '^\s+url "https://github.com/.*/releases/download/.*\.tar\.gz"$' "$FORMULA")
if [[ "${#url_lines[@]}" -ne 4 ]]; then
  echo "Error: $FORMULA names ${#url_lines[@]} release tarballs, not four" >&2
  exit 1
fi

# The checksum of a tarball is the first sha256 line from its URL on: for the
# first, the one of the formula itself under its version; for the others, the
# one under the URL inside the architecture block.
checksum_line_of() {
  local from="$1"
  awk -v from="$from" 'NR >= from && /^[[:space:]]+sha256 "/ { print NR; exit }' "$FORMULA"
}

for i in "${!platforms[@]}"; do
  line="${url_lines[$i]%%:*}"
  sed -i -E "${line}s| \"https://github.com/.*/releases/download/.*\"| \"${urls[$i]}\"|" "$FORMULA"
  checksum_line="$(checksum_line_of "$line")"
  if [[ -z "$checksum_line" ]]; then
    echo "Error: no checksum line from the URL of ${platforms[$i]} on" >&2
    exit 1
  fi
  sed -i -E "${checksum_line}s|\"[0-9a-f]{64}\"|\"${checksums[$i]}\"|" "$FORMULA"
done

ruby -c "$FORMULA" >/dev/null || {
  echo "Error: $FORMULA does not parse after the rewrite" >&2
  exit 1
}

echo "Formula/rbm.rb is at v$version: four URLs and four checksums (the version is read from the first URL)"
