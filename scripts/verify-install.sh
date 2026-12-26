#!/usr/bin/env bash
# Install an rbm binary the way a user does, in a private home, and check that
# a new shell finds it and completes with it. Then uninstall and check that
# the home is as it was.
#
#   scripts/verify-install.sh <path to a runnable rbm binary>
#
# Runs as a plain user on Linux and on macOS, with whatever of bash, zsh, and
# fish is installed. It needs no root and touches nothing outside a temporary
# directory, so it is safe on a developer machine and in CI.
set -euo pipefail

BINARY="${1:?path to a runnable rbm binary required}"
BINARY="$(cd -- "$(dirname -- "$BINARY")" && pwd -P)/$(basename -- "$BINARY")"
HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
"$BINARY" --version >/dev/null || {
  echo "Error: $BINARY does not run on this machine" >&2
  exit 1
}

work="$(mktemp -d "${TMPDIR:-/tmp}/rbm-verify.XXXXXX")"
trap 'rm -rf -- "$work"' EXIT
release="$work/release"
home="$work/home"
mkdir -p "$release/bin" "$home"
cp "$BINARY" "$release/bin/rbm"
cp "$HERE/install.sh" "$HERE/uninstall.sh" "$release/"

# The machine's PATH: `rbm` must be reachable only through the startup files.
BASE_PATH="$PATH"
fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# Run a command as the user of the private home: with their PATH, and without
# the variables that would send the installer or a shell to another user's
# configuration. The image of GitHub's runner exports XDG_CONFIG_HOME, which
# rbm follows: an install.sh that kept it put the fish completion where the
# runner's own fish looks, and the new fish, started without it, found nothing.
as_user() {
  local program="$1"
  shift
  env -u ZDOTDIR -u XDG_DATA_HOME -u XDG_CONFIG_HOME -u BASH_ENV \
    HOME="$home" PATH="$BASE_PATH" "$program" "$@"
}

have() {
  command -v "$1" >/dev/null 2>&1
}

command -v rbm >/dev/null 2>&1 && fail "rbm is already on PATH; the check needs it unreachable"

for target in bash zsh fish; do
  have "$target" || {
    echo "skipped: $target is not installed"
    continue
  }
  echo "=== $target: install.sh --user, then a new $target"
  as_user env "SHELL=$(command -v "$target")" \
    bash "$release/install.sh" --user --yes --shell "$target" >/dev/null
  [[ -x "$home/.local/bin/rbm" ]] || fail "install.sh did not install the binary"

  # The user's own configuration runs compinit later than ~/.zshenv. The -u
  # skips its security audit: CI images open /usr/share, where the completion
  # of zsh itself lives, to every user, and compinit would stop with a question.
  [[ "$target" != zsh ]] || echo 'autoload -Uz compinit && compinit -u' >"$home/.zshrc"

  case "$target" in
    bash)
      for mode in --login -i; do
        found="$(as_user bash "$mode" -c 'command -v rbm' 2>/dev/null | tail -n 1)"
        [[ "$found" == "$home/.local/bin/rbm" ]] ||
          fail "bash $mode did not find rbm through the startup file (got: $found)"
      done
      ;;
    zsh | fish)
      # shellcheck disable=SC2016 # the code runs in the other shell
      found="$(as_user "$target" -c 'command -v rbm' 2>/dev/null | tail -n 1)" || true
      [[ "$found" == "$home/.local/bin/rbm" ]] ||
        fail "$target did not find rbm through the startup file (got: $found)"
      ;;
  esac
  echo "ok: $target finds rbm"

  echo "=== $target: complete in a new $target by pressing Tab"
  as_user "$HERE/verify-completion.sh" "$target" "$target"
  echo "ok: $target"

  echo "=== $target: uninstall.sh"
  # The scope it was installed with: without it, uninstall.sh would go for a
  # system-wide rbm of this machine before the one in the private home.
  as_user bash "$release/uninstall.sh" --user --yes >/dev/null 2>&1
  [[ ! -e "$home/.local/bin/rbm" ]] || fail "uninstall.sh left the binary behind"
  leftovers="$(find "$home" -name '*rbm*' -not -path "$home/.local" 2>/dev/null)"
  [[ -z "$leftovers" ]] || fail "uninstall.sh left files behind: $leftovers"
  if grep -rq '# >>> rbm >>>' "$home" 2>/dev/null; then
    fail "uninstall.sh left a startup block behind"
  fi
  echo "ok: $target removed"
done

echo "ALL INSTALL CHECKS PASSED"
