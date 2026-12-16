#!/usr/bin/env bash
# Run verify-packages.sh inside the container of one distribution.
#
#   scripts/verify-in-docker.sh <ubuntu|debian|fedora|arch|alpine>
#
# Needs a staged dist/ tree (release-stage.sh and release-package.sh) and a
# working Docker. Every shell and package manager is installed first so the
# check reflects what a user of that distribution actually gets.
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

case "$1" in
  ubuntu)
    image="ubuntu:24.04"
    prepare='apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq zsh fish bash-completion && apt-get install -y -qq /dist/packages/rbm_*_amd64.deb'
    ;;
  debian)
    image="debian:12"
    prepare='apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq zsh fish bash-completion && apt-get install -y -qq /dist/packages/rbm_*_amd64.deb'
    ;;
  fedora)
    image="fedora:41"
    # The base image ships util-linux without runuser/su.
    prepare='dnf install -y -q zsh fish bash-completion util-linux && dnf install -y -q /dist/packages/rbm-*.x86_64.rpm'
    ;;
  arch)
    image="archlinux:latest"
    prepare='pacman -Sy --noconfirm --needed zsh fish bash-completion && pacman -U --noconfirm /dist/packages/rbm-*-x86_64.pkg.tar.zst'
    ;;
  alpine)
    image="alpine:3.21"
    prepare='apk add --no-cache zsh fish bash bash-completion && apk add --allow-untrusted /dist/packages/rbm_*_x86_64.apk'
    ;;
  *)
    echo "usage: verify-in-docker.sh <ubuntu|debian|fedora|arch|alpine>" >&2
    exit 2
    ;;
esac

exec docker run --rm \
  -v "$ROOT/dist:/dist:ro" \
  -v "$ROOT/scripts:/scripts:ro" \
  "$image" sh -c "$prepare >/dev/null 2>&1; bash /scripts/verify-packages.sh $1"
