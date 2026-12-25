#!/usr/bin/env bash
# Build one target of a release into dist/.
#
#   scripts/release-stage.sh <target-triple> <asset-platform>
#
# For example:
#   scripts/release-stage.sh x86_64-unknown-linux-musl linux-x64
#   scripts/release-stage.sh aarch64-apple-darwin macos-arm64
#
# Leaves dist/<asset-platform>/rbm for the packagers and
# dist/rbm-v<version>-<asset-platform>.tar.gz for install.sh users. Runs on
# Linux with GNU tar and on macOS with bsdtar.
set -euo pipefail

TARGET="${1:?target triple required}"
ASSET="${2:?asset platform required, for example linux-x64 or macos-arm64}"

VERSION="${RBM_RELEASE_VERSION:-$(sed -n '/^\[package\]/,/^\[/p' Cargo.toml |
  sed -n 's/^version *= *"\(.*\)"/\1/p')}"
TARBALL="dist/rbm-v$VERSION-$ASSET.tar.gz"

mkdir -p "dist/$ASSET"
cargo build --release --locked --target "$TARGET"
cp "target/$TARGET/release/rbm" "dist/$ASSET/rbm"

# Registration scripts are shell text with no architecture- or platform-specific
# content, so they are generated once, from a binary the build host can execute.
# A cross-built binary, such as an Intel Mac one, may not run where it was built.
if "dist/$ASSET/rbm" --version >/dev/null 2>&1 && [[ ! -f dist/completions/rbm.bash ]]; then
  mkdir -p dist/completions
  "dist/$ASSET/rbm" set completion generate bash > dist/completions/rbm.bash
  "dist/$ASSET/rbm" set completion generate zsh > dist/completions/_rbm
  "dist/$ASSET/rbm" set completion generate fish > dist/completions/rbm.fish
fi

stage="$(mktemp -d "${TMPDIR:-/tmp}/rbm-release.XXXXXX")"
trap 'rm -rf -- "$stage" "$stage.list"' EXIT
mkdir -p "$stage/bin"
cp "dist/$ASSET/rbm" "$stage/bin/rbm"
cp scripts/install.sh scripts/uninstall.sh "$stage/"
cp README.md LICENSE "$stage/"
chmod 0755 "$stage/bin"
chmod 0755 "$stage/bin/rbm" "$stage/install.sh" "$stage/uninstall.sh"
chmod 0644 "$stage/README.md" "$stage/LICENSE"

# A reproducible archive: a fixed entry order, everything owned by root, the
# release commit as timestamp, and no timestamp in the gzip header.
if [[ -n "${SOURCE_DATE_EPOCH:-}" ]]; then
  # `touch -t` is the one timestamp format GNU and BSD both read, by the time
  # of this machine; the epoch is converted to it by whichever `date` syntax
  # this system understands.
  stamp="$(date -d "@$SOURCE_DATE_EPOCH" +%Y%m%d%H%M.%S 2>/dev/null ||
    date -r "$SOURCE_DATE_EPOCH" +%Y%m%d%H%M.%S)"
  find "$stage" -exec touch -t "$stamp" {} +
fi
(
  cd "$stage"
  find . -mindepth 1 | LC_ALL=C sort
) > "$stage.list"

if [[ "$(tar --version 2>/dev/null)" == *"GNU tar"* ]]; then
  options=(--numeric-owner --owner=0 --group=0 --no-recursion)
else
  # bsdtar, the tar of macOS; it takes ownership but no timestamp.
  options=(--uid 0 --gid 0 --uname root --gname root --no-recursion)
fi
tar -cf - "${options[@]}" -C "$stage" -T "$stage.list" |
  gzip -n > "$TARBALL"
echo "staged dist/$ASSET/rbm and $TARBALL"
