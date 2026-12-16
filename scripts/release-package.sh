#!/usr/bin/env bash
# Build the .deb, .rpm, .apk and Arch Linux packages from a staged dist/ tree.
#
#   scripts/release-package.sh
#
# Requires release-stage.sh for every architecture and nfpm on PATH.
set -euo pipefail

VERSION="${RBM_RELEASE_VERSION:-$(sed -n '/^\[package\]/,/^\[/p' Cargo.toml |
  sed -n 's/^version *= *"\(.*\)"/\1/p')}"
command -v nfpm >/dev/null 2>&1 || {
  echo "Error: nfpm is required (see https://nfpm.goreleaser.com)" >&2
  exit 1
}

mkdir -p dist/packages
for pair in x64:amd64 arm64:arm64; do
  asset_arch="${pair%%:*}"
  nfpm_arch="${pair##*:}"
  if [[ ! -f "dist/$asset_arch/rbm" ]]; then
    echo "Error: dist/$asset_arch/rbm is missing; run scripts/release-stage.sh for it first" >&2
    exit 1
  fi
  for packager in deb rpm apk archlinux; do
    ARCH="$nfpm_arch" RBM_BIN="dist/$asset_arch/rbm" VERSION="$VERSION" \
      nfpm package --config packaging/nfpm.yaml \
        --packager "$packager" --target dist/packages
  done
done
