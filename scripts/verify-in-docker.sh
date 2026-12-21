#!/usr/bin/env bash
# Run verify-packages.sh inside the container of one distribution.
#
#   scripts/verify-in-docker.sh <ubuntu|ubuntu22|debian|fedora|rocky|arch|opensuse|alpine>
#
# Needs a staged dist/ tree (release-stage.sh and release-package.sh) and a
# working Docker. Every shell, with python3 for the completion check, and the
# package manager are installed first so the check reflects what a user of
# that distribution actually gets.
#
# RBM_TEST_BASH may name a bash binary on the host to mount into the container,
# for example a build of Apple's bash 3.2; it must run on the distribution.
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

case "$1" in
  ubuntu)
    image="ubuntu:24.04"
    prepare='apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq zsh fish bash-completion python3 && apt-get install -y -qq /dist/packages/rbm_*_amd64.deb'
    ;;
  ubuntu22)
    image="ubuntu:22.04"
    prepare='apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq zsh fish bash-completion python3 && apt-get install -y -qq /dist/packages/rbm_*_amd64.deb'
    ;;
  debian)
    image="debian:12"
    prepare='apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq zsh fish bash-completion python3 && apt-get install -y -qq /dist/packages/rbm_*_amd64.deb'
    ;;
  fedora)
    image="fedora:41"
    # The base image ships util-linux without runuser/su.
    prepare='dnf install -y -q zsh fish bash-completion util-linux python3 && dnf install -y -q /dist/packages/rbm-*.x86_64.rpm'
    ;;
  rocky)
    image="rockylinux:9"
    # fish on RHEL clones lives in EPEL.
    prepare='dnf install -y -q zsh bash-completion util-linux epel-release python3 && dnf install -y -q fish && dnf install -y -q /dist/packages/rbm-*.x86_64.rpm'
    ;;
  arch)
    image="archlinux:latest"
    prepare='pacman -Sy --noconfirm --needed zsh fish bash-completion python && pacman -U --noconfirm /dist/packages/rbm-*-x86_64.pkg.tar.zst'
    ;;
  opensuse)
    image="opensuse/leap:15"
    # The base image ships neither tar nor useradd.
    prepare='zypper --non-interactive --quiet install zsh fish bash bash-completion tar gzip util-linux shadow python3 && zypper --non-interactive --quiet install --allow-unsigned-rpm /dist/packages/rbm-*.x86_64.rpm'
    ;;
  alpine)
    image="alpine:3.21"
    prepare='apk add --no-cache zsh fish bash bash-completion python3 && apk add --allow-untrusted /dist/packages/rbm_*_x86_64.apk'
    ;;
  *)
    echo "usage: verify-in-docker.sh <ubuntu|ubuntu22|debian|fedora|rocky|arch|opensuse|alpine>" >&2
    exit 2
    ;;
esac

mounts=(-v "$ROOT/dist:/dist:ro" -v "$ROOT/scripts:/scripts:ro")
environment=()
if [[ -n "${RBM_TEST_BASH:-}" ]]; then
  RBM_TEST_BASH="$(cd -- "$(dirname -- "$RBM_TEST_BASH")" && pwd -P)/$(basename -- "$RBM_TEST_BASH")"
  mounts+=(-v "$RBM_TEST_BASH:/opt/rbm-test-bash:ro")
  environment=(-e "RBM_TEST_BASH=/opt/rbm-test-bash")
fi

# Alpine has no bash before its packages are installed, hence `sh -c`.
exec docker run --rm "${mounts[@]}" "${environment[@]}" \
  "$image" sh -c "$prepare >/dev/null 2>&1; bash /scripts/verify-packages.sh $1"
