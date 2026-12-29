#!/usr/bin/env bash
# Install an rbm binary the way a user does, in a private home, and check that
# the installer shows its plan and asks once, and that a new shell finds the
# binary and completes with it. Then uninstall and check that the home is as
# it was.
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

# The home without rbm: no binary, no file of its own, no block in a startup file.
home_is_clean() {
  local leftovers
  [[ ! -e "$home/.local/bin/rbm" ]] || fail "uninstall.sh left the binary behind"
  leftovers="$(find "$home" -name '*rbm*' -not -path "$home/.local" 2>/dev/null)"
  [[ -z "$leftovers" ]] || fail "uninstall.sh left files behind: $leftovers"
  if grep -rq '# >>> rbm >>>' "$home" 2>/dev/null; then
    fail "uninstall.sh left a startup block behind"
  fi
}

# Run the installer on a pseudo-terminal, type ANSWER at its one question,
# and print what the terminal showed, without the escape sequences that move
# and color it. As a terminal emulator gives one, the pty is the controlling
# terminal too, which is where the installer asks.
on_a_terminal() {
  local answer="$1"
  shift
  # Always through as_user: the installer is to write into the private home.
  as_user python3 - "$answer" -- "$@" <<'EOF' | sed -e "s/$(printf '\033')\[[0-9;?]*[a-zA-Z]//g"
import os, pty, select, signal, sys, time

answer = sys.argv[1]
arguments = sys.argv[sys.argv.index("--") + 1:]
pid, master = pty.fork()
if pid == 0:
    os.execvp(arguments[0], arguments)
shown = b""
sent = False
deadline = time.time() + 120
while time.time() < deadline:
    ready, _, _ = select.select([master], [], [], 0.1)
    if ready:
        try:
            data = os.read(master, 4096)
        except OSError:
            data = b""
        if not data:
            break
        shown += data
        if not sent and b"Proceed? [Y/n]" in shown:
            time.sleep(0.3)
            os.write(master, answer.encode() + b"\r")
            sent = True
    finished, _ = os.waitpid(pid, os.WNOHANG)
    if finished:
        while select.select([master], [], [], 0.5)[0]:
            try:
                data = os.read(master, 4096)
            except OSError:
                break
            if not data:
                break
            shown += data
        break
else:
    os.kill(pid, signal.SIGKILL)
    shown += b"[timed out]"
os.close(master)
sys.stdout.buffer.write(shown)
EOF
}

# On a terminal the installer shows the plan and asks once: `Proceed?`,
# answered with n the first time, so that nothing is written, and with Enter
# the second time. The completion files and their hooks are left alone here,
# so that the home stays the user's own.
if have python3; then
  echo "=== on a terminal: the plan, and one question answered with n"
  shown="$(on_a_terminal n bash "$release/install.sh" --user --no-completions)"
  [[ "$(grep -o '\[Y/n\]' <<<"$shown" | wc -l)" -eq 1 ]] ||
    fail "the installer did not ask exactly once on a terminal (got:$shown)"
  [[ "$shown" == *"Plan:"* && "$shown" == *"for the current user"* ]] ||
    fail "the installer did not show the plan on a terminal (got:$shown)"
  [[ "$shown" == *"Aborted: nothing was changed."* ]] ||
    fail "the installer did not stop at n (got:$shown)"
  [[ ! -e "$home/.local/bin/rbm" ]] || fail "the installer wrote the binary after n"
  echo "ok: one question, and nothing written after n"

  echo "=== on a terminal: Enter installs"
  shown="$(on_a_terminal "" bash "$release/install.sh" --user)"
  [[ "$shown" == *"Next steps:"* && "$shown" == *"rbm init --demo"* ]] ||
    fail "the installer did not say what to do next (got:$shown)"
  [[ -x "$home/.local/bin/rbm" ]] || fail "install.sh did not install the binary"
  as_user bash "$release/uninstall.sh" --user --yes >/dev/null 2>&1
  home_is_clean
  echo "ok: installed, and removed again"
else
  echo "skipped: python3 is not installed, so the installer is not asked on a terminal"
fi

for target in bash zsh fish; do
  have "$target" || {
    echo "skipped: $target is not installed"
    continue
  }
  echo "=== $target: install.sh --user, then a new $target"
  # With --yes the plan is shown and nothing is asked.
  shown="$(as_user env "SHELL=$(command -v "$target")" \
    bash "$release/install.sh" --user --yes --shell "$target")"
  [[ -x "$home/.local/bin/rbm" ]] || fail "install.sh did not install the binary"
  [[ "$shown" == *"Plan:"* && "$shown" == *"Completions:"* && ! "$shown" =~ \[Y/n\] ]] ||
    fail "install.sh --yes did not show the plan alone (got:$shown)"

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
  home_is_clean
  echo "ok: $target removed"
done

echo "ALL INSTALL CHECKS PASSED"
