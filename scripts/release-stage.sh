#!/usr/bin/env bash
# Build one architecture of a release into dist/.
#
#   scripts/release-stage.sh <target-triple> <asset-arch>
#
# Leaves dist/<asset-arch>/rbm for the packagers and
# dist/rbm-v<version>-linux-<asset-arch>.tar.gz for install.sh users.
set -euo pipefail

TARGET="${1:?target triple required}"
ASSET_ARCH="${2:?asset arch required}"

VERSION="${RBM_RELEASE_VERSION:-$(sed -n '/^\[package\]/,/^\[/p' Cargo.toml |
  sed -n 's/^version *= *"\(.*\)"/\1/p')}"
TARBALL="dist/rbm-v$VERSION-linux-$ASSET_ARCH.tar.gz"

mkdir -p "dist/$ASSET_ARCH"
cargo build --release --locked --target "$TARGET"
cp "target/$TARGET/release/rbm" "dist/$ASSET_ARCH/rbm"

# Registration scripts are shell text with no architecture-specific content,
# so they are generated once, from a binary the build host can execute.
if "dist/$ASSET_ARCH/rbm" --version >/dev/null 2>&1; then
  mkdir -p dist/completions
  "dist/$ASSET_ARCH/rbm" completions generate bash > dist/completions/rbm.bash
  "dist/$ASSET_ARCH/rbm" completions generate zsh > dist/completions/_rbm
  "dist/$ASSET_ARCH/rbm" completions generate fish > dist/completions/rbm.fish
fi

stage="$(mktemp -d "${TMPDIR:-/tmp}/rbm-release.XXXXXX")"
trap 'rm -rf -- "$stage"' EXIT
mkdir -p "$stage/bin"
cp "dist/$ASSET_ARCH/rbm" "$stage/bin/rbm"
cp scripts/install.sh scripts/uninstall.sh "$stage/"
cp README.md LICENSE "$stage/"
chmod 0755 "$stage" "$stage/bin"
chmod 0755 "$stage/bin/rbm" "$stage/install.sh" "$stage/uninstall.sh"
chmod 0644 "$stage/README.md" "$stage/LICENSE"

tar -czf "$TARBALL" \
  --sort=name --owner=0 --group=0 --numeric-owner \
  --mtime="${SOURCE_DATE_EPOCH:+@$SOURCE_DATE_EPOCH}" \
  -C "$stage" .
echo "staged dist/$ASSET_ARCH/rbm and $TARBALL"
