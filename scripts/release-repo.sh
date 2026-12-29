#!/usr/bin/env bash
# Build the apt and the dnf repository of a release into a directory, for
# GitHub Pages, and export the public key they are signed with.
#
#   scripts/release-repo.sh <directory>
#
# <directory> holds the assets of a release as published: the .deb and .rpm
# packages of both Linux architectures and SHA256SUMS. What comes out is
# served as it is, under https://unnc-aim.github.io/rbm/:
#
#   apt/   a Debian repository: dists/stable, with Packages.gz per
#          architecture, a Release signed into Release.gpg and InRelease,
#          and the packages in a pool
#   rpm/   x86_64/ and aarch64/, a dnf repository each: the packages signed,
#          the metadata signed into repomd.xml.asc
#   gpg/rbm.asc   the public key, to import before either is used
#
# The packages are signed with the private key in the secret RBM_REPO_KEY: an
# armored private key without a passphrase. Make one with
#   gpg --batch --gen-key <<'EOF'
#   %no-protection
#   Key-Type: RSA
#   Key-Length: 3072
#   Name-Real: rbm repository
#   Name-Email: <an address of yours>
#   Expire-Date: 0
#   %commit
#   EOF
# and put the output of
#   gpg --armor --export-secret-keys <its key id>
# under Settings > Secrets and variables > Actions, named RBM_REPO_KEY. Keep
# that output: the public key exported at every build must be the one already
# imported on the machines that use the repository, so the key is made once.
#
# Needs dpkg-dev, apt, createrepo_c, rpm-sign and gnupg2, and runs as root or
# with a writable HOME for the GPG keyring.
set -euo pipefail

fail() {
  echo "Error: $*" >&2
  exit 1
}

DIR="${1:?usage: release-repo.sh <directory>}"
DIR="$(cd -- "$DIR" 2>/dev/null && pwd)" || fail "usage: release-repo.sh <directory>, one that holds a release"

# Platform of the release : Debian architecture : Fedora architecture.
architectures="linux-x64:amd64:x86_64 linux-arm64:arm64:aarch64"

# --- the assets, as published -------------------------------------------------

cd "$DIR"
[[ -f SHA256SUMS ]] || fail "SHA256SUMS is missing from $DIR"
version="$(sed -n 's/^[0-9a-f]*  rbm-v\(.*\)-linux-x64\.tar\.gz$/\1/p' SHA256SUMS)"
[[ -n "$version" ]] || fail "SHA256SUMS names no rbm-v<version>-linux-x64.tar.gz"
assets=()
for item in $architectures; do
  platform="${item%%:*}"
  for extension in deb rpm; do
    assets+=("rbm-v$version-$platform.$extension")
  done
done
assets+=("SHA256SUMS")
sha256sum -c SHA256SUMS --ignore-missing --quiet ||
  fail "a package of v$version does not match its SHA256SUMS entry"
for asset in "${assets[@]}"; do
  [[ -f "$asset" ]] || fail "release asset '$asset' is missing"
done
echo "v$version: every package is as SHA256SUMS says"

# --- the key -------------------------------------------------------------------

# The keyring lives in a temporary home: nothing is read from, or left in,
# that of whoever runs this.
export GNUPGHOME
GNUPGHOME="$(mktemp -d "${TMPDIR:-/tmp}/rbm-repo-gpg.XXXXXX")"
chmod 700 "$GNUPGHOME"
trap 'rm -rf -- "$GNUPGHOME"' EXIT
GPG_TTY="$(tty 2>/dev/null || true)"
export GPG_TTY

[[ -n "${RBM_REPO_KEY:-}" ]] || fail "the secret RBM_REPO_KEY is not set"
printf '%s\n' "$RBM_REPO_KEY" | gpg --batch --import 2>/dev/null ||
  fail "RBM_REPO_KEY is not a key GPG can import"
secret_keys="$(gpg --batch --list-secret-keys --with-colons)"
[[ "$(grep -c '^sec:' <<<"$secret_keys")" -eq 1 ]] ||
  fail "RBM_REPO_KEY must hold exactly one private key"
keyid="$(awk -F: '$1 == "sec" { print $5; exit }' <<<"$secret_keys")"
[[ -n "$keyid" ]] || fail "RBM_REPO_KEY holds no private key"
mkdir -p gpg
gpg --batch --armor --export "$keyid" >gpg/rbm.asc
echo "gpg/rbm.asc: the public key $keyid"

# --- apt -----------------------------------------------------------------------

# The pool under Debian names, since dpkg-scanpackages goes by the file name.
for item in $architectures; do
  deb_arch="${item#*:}"
  deb_arch="${deb_arch%%:*}"
  mkdir -p "apt/pool/stable/main/r/rbm"
  cp "rbm-v$version-${item%%:*}.deb" \
    "apt/pool/stable/main/r/rbm/rbm_$version-1_$deb_arch.deb"
done

# apt reads InRelease first, the Release file clearsigned; Release.gpg is the
# detached signature of the same file for the older apt.
apt_dir="apt/dists/stable"
for item in $architectures; do
  deb_arch="${item#*:}"
  deb_arch="${deb_arch%%:*}"
  binary="main/binary-$deb_arch"
  mkdir -p "$apt_dir/$binary"
  # A scan that finds nothing writes an empty Packages, which apt would take
  # for a repository without rbm: that is a failure here.
  packages="$(cd apt && dpkg-scanpackages -a "$deb_arch" pool)"
  [[ "$packages" == *"Package: rbm"$'\n'* ]] ||
    fail "no $deb_arch package found for the apt repository"
  printf '%s\n' "$packages" >"$apt_dir/$binary/Packages"
  gzip -9n -c "$apt_dir/$binary/Packages" >"$apt_dir/$binary/Packages.gz"
done
(cd "$apt_dir" && apt-ftparchive release . \
  -o APT::FTPArchive::Release::Suite=stable \
  -o APT::FTPArchive::Release::Codename=stable \
  -o APT::FTPArchive::Release::Architectures="amd64 arm64" \
  -o APT::FTPArchive::Release::Components=main \
  -o APT::FTPArchive::Release::Origin=rbm \
  -o APT::FTPArchive::Release::Label=rbm \
  -o APT::FTPArchive::Release::Date="$(date -u -R)" \
  >Release)

# Signed by the key of this build: the one the users have imported.
gpg --batch --yes --pinentry-mode loopback --local-user "$keyid" \
  --detach-sign --armor --output "$apt_dir/Release.gpg" "$apt_dir/Release"
gpg --batch --yes --pinentry-mode loopback --local-user "$keyid" \
  --clearsign --output "$apt_dir/InRelease" "$apt_dir/Release"
echo "apt/: dists/stable for amd64 and arm64, signed"

# --- rpm -----------------------------------------------------------------------

# rpmsign signs with the GPG keyring alone: the rpm database is not read, so
# this runs as any user, and the key is imported where the repository is used.
for item in $architectures; do
  rpm_arch="${item##*:}"
  mkdir -p "rpm/$rpm_arch"
  cp "rbm-v$version-${item%%:*}.rpm" "rpm/$rpm_arch/"
  rpm --define "%_gpg_name $keyid" --addsign "rpm/$rpm_arch/rbm-v$version-${item%%:*}.rpm" 2>/dev/null
  createrepo_c -q "rpm/$rpm_arch"
  # createrepo_c signs nothing: the signature of the metadata is a detached
  # one over repomd.xml, as every dnf repository publishes it.
  gpg --batch --yes --pinentry-mode loopback --local-user "$keyid" \
    --detach-sign --armor \
    --output "rpm/$rpm_arch/repodata/repomd.xml.asc" \
    "rpm/$rpm_arch/repodata/repomd.xml"
done
echo "rpm/: x86_64 and aarch64, the packages and the metadata signed"

# A page at the root, so the address does not open a listing of files.
cat >index.html <<'EOF'
<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>rbm: apt and dnf repositories</title>
</head>
<body>
  <h1>rbm: apt and dnf repositories</h1>
  <p>
    The packages of <a href="https://github.com/unnc-aim/rbm">rbm</a>, for apt
    and dnf: see <a href="https://github.com/unnc-aim/rbm#distribution-packages">Distribution packages</a>
    in the README. The public key is <a href="gpg/rbm.asc">gpg/rbm.asc</a>.
  </p>
</body>
</html>
EOF

echo "the repository is in $DIR"
