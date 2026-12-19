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
#
# Set RBM_TEST_BASH to another bash binary, such as a build of Apple's bash
# 3.2, to run install.sh and uninstall.sh with that interpreter.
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

# The interpreter the installer scripts are run with.
INSTALL_BASH="${RBM_TEST_BASH:-bash}"

# Run a shell the way a user opens it, with the private home.
shell() {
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
  HOME="$home" SHELL="$(command -v "$target")" \
    "$INSTALL_BASH" "$release/install.sh" --user --yes --shell "$target" >/dev/null
  [[ -x "$home/.local/bin/rbm" ]] || fail "install.sh did not install the binary"

  case "$target" in
    bash)
      for mode in --login -i; do
        found="$(shell bash "$mode" -c 'command -v rbm' 2>/dev/null | tail -n 1)"
        [[ "$found" == "$home/.local/bin/rbm" ]] ||
          fail "bash $mode did not find rbm through the startup file (got: $found)"
      done
      ;;
    zsh)
      # The user's own configuration runs compinit later than ~/.zshenv.
      # shellcheck disable=SC2016 # the code runs in zsh, where it expands
      shell zsh -c '
        command -v rbm >/dev/null || exit 9
        autoload -Uz compinit && compinit -u
        (( $+functions[_rbm] )) || exit 8
        _rbm
        _describe() { local name="${@: -1}"; print -r -- "${(P)name}"; }
        words=(rbm comp); CURRENT=2; _clap_dynamic_completer_rbm
      ' >"$home/out" 2>/dev/null || fail "zsh did not register the rbm completion"
      grep -q '^completions' "$home/out" || fail "zsh offered no candidates (got: $(cat "$home/out"))"
      ;;
    fish)
      # shellcheck disable=SC2016 # the code runs in fish, where it expands
      shell fish -c '
        command -v rbm >/dev/null; or exit 9
        contains $HOME/.local/bin $PATH; or exit 8
        complete --do-complete="rbm comp"
      ' >"$home/out" 2>/dev/null || fail "fish did not find rbm through the startup file"
      grep -q '^completions' "$home/out" || fail "fish offered no candidates (got: $(cat "$home/out"))"
      ;;
  esac
  echo "ok: $target"

  echo "=== $target: uninstall.sh"
  HOME="$home" "$INSTALL_BASH" "$release/uninstall.sh" --yes >/dev/null 2>&1
  [[ ! -e "$home/.local/bin/rbm" ]] || fail "uninstall.sh left the binary behind"
  leftovers="$(find "$home" -name '*rbm*' -not -path "$home/.local" 2>/dev/null)"
  [[ -z "$leftovers" ]] || fail "uninstall.sh left files behind: $leftovers"
  if grep -rq '# >>> rbm >>>' "$home" 2>/dev/null; then
    fail "uninstall.sh left a startup block behind"
  fi
  echo "ok: $target removed"
done

echo "ALL INSTALL CHECKS PASSED"
