#!/usr/bin/env bash
# Verify built rbm packages and installers on one distribution.
#
# Runs as root inside a distro container with the release dist/ tree mounted
# read-only at /dist:
#
#   docker run --rm -v "$PWD/dist:/dist:ro" <image> bash scripts/verify-packages.sh <flavor>
#
# Flavors: ubuntu | ubuntu22 | debian | fedora | rocky | arch | opensuse | alpine
#
# Set RBM_TEST_BASH to another bash binary, such as a build of Apple's bash
# 3.2, to run the installer scripts with that interpreter as well.
set -euo pipefail

FLAVOR="${1:?flavor required (ubuntu, ubuntu22, debian, fedora, rocky, arch, opensuse, alpine)}"
VERSION="$(basename /dist/rbm-v*-linux-x64.tar.gz |
  sed -E 's/^rbm-v(.*)-linux-x64\.tar\.gz$/\1/')"
TARBALL="/dist/rbm-v$VERSION-linux-x64.tar.gz"

# A distribution package follows the conventions of its distribution.
case "$FLAVOR" in
  ubuntu* | debian) PACKAGE_ZSH=/usr/share/zsh/vendor-completions/_rbm ;;
  *) PACKAGE_ZSH=/usr/share/zsh/site-functions/_rbm ;;
esac
# install.sh uses the local-software layout instead, the same on every system.
LOCAL_FILES=(
  /usr/local/share/bash-completion/completions/rbm
  /usr/local/share/zsh/site-functions/_rbm
  /etc/fish/completions/rbm.fish
)
# Snippets in other shells are kept as plain text so they are parsed only by
# the shell that runs them, which is why the expansions must stay literal.
# shellcheck disable=SC2016
ZSH_CANDIDATES='
_describe() { local name="${@: -1}"; print -r -- "${(P)name}"; }
words=(rbm completions g); CURRENT=3; _clap_dynamic_completer_rbm
'
# shellcheck disable=SC2016
ZSH_REGISTERED='autoload -Uz compinit && compinit -u; [[ ${_comps[rbm]-} == _rbm ]] || exit 9; _rbm'
# shellcheck disable=SC2016
FISH_USER='complete --do-complete="rbm completions g"; or exit 9; contains $HOME/.local/bin $PATH'

fail() {
  echo "FAIL [$FLAVOR]: $*" >&2
  exit 1
}

say() {
  printf '\n=== [%s] %s\n' "$FLAVOR" "$*"
}

# Complete `rbm completions g` through the real bash-completion machinery.
bash_candidates() {
  # shellcheck disable=SC1090,SC1091 # the location differs per distribution
  {
    source "${BASH_COMPLETION:-/usr/share/bash-completion/bash_completion}" ||
      source /etc/bash_completion
  } 2>/dev/null || fail "bash-completion is not installed"
  local loader
  for loader in _comp_load_completion __load_completion _completion_loader; do
    if declare -F "$loader" >/dev/null; then
      "$loader" rbm
      break
    fi
  done
  local COMP_WORDS=(rbm completions g) COMP_CWORD=3 COMP_TYPE=9 COMPREPLY=()
  _clap_complete_rbm rbm g completions g
  echo "${COMPREPLY[*]}"
}

expect_generate() {
  local what="$1" output="$2"
  [[ "$output" == *generate* ]] || fail "$what did not offer 'generate' (got: $output)"
  echo "ok: $what -> $output"
}

as_tester() {
  if command -v runuser >/dev/null 2>&1; then
    runuser -u tester -- env HOME=/home/tester PATH="$PATH" "$@"
  else
    # Minimal images such as Alpine only ship `su`; quote the command for bash.
    local command
    printf -v command '%q ' env HOME=/home/tester PATH="$PATH" "$@"
    su tester -s /bin/bash -c "$command"
  fi
}

owned_by_tester() {
  [[ "$(stat -c '%U' "$1")" == tester ]] || fail "$1 is not owned by the user"
}

# Compare two files without depending on diffutils being installed.
same_content() {
  [[ "$(sha256sum <"$1")" == "$(sha256sum <"$2")" ]]
}

# No managed block may survive an uninstall anywhere in the user's home.
no_block_left() {
  if grep -rq '# >>> rbm >>>' /home/tester 2>/dev/null; then
    fail "a startup block was left behind in /home/tester"
  fi
}

command -v rbm >/dev/null 2>&1 || fail "rbm is not on PATH"
echo "rbm: $(rbm --version)"

say "the package ships exactly what rbm generates"
for entry in \
  "bash:/usr/share/bash-completion/completions/rbm" \
  "zsh:$PACKAGE_ZSH" \
  "fish:/usr/share/fish/vendor_completions.d/rbm.fish"; do
  shell="${entry%%:*}"
  file="${entry#*:}"
  [[ -f "$file" ]] || fail "the package did not install $file"
  rbm completions generate "$shell" >"/tmp/rbm-expected-$shell"
  same_content "/tmp/rbm-expected-$shell" "$file" ||
    fail "$file differs from 'rbm completions generate $shell'"
  echo "ok: $file"
done

say "bash: completion is live without restarting"
expect_generate "bash system" \
  "$(bash --noprofile --norc -c "$(declare -f bash_candidates); bash_candidates")"

say "zsh: the default fpath picks the file up"
expect_generate "zsh system" "$(zsh -c "$ZSH_REGISTERED; $ZSH_CANDIDATES")"

say "fish: the vendor directory is scanned"
expect_generate "fish system" \
  "$(fish -c 'complete --do-complete="rbm completions g"')"

say "uninstalling the package removes every installed file"
case "$FLAVOR" in
  ubuntu* | debian) dpkg -r rbm >/dev/null ;;
  fedora | rocky | opensuse) rpm -e rbm >/dev/null ;;
  arch) pacman -R --noconfirm rbm >/dev/null ;;
  alpine) apk del rbm >/dev/null ;;
esac
for file in /usr/share/bash-completion/completions/rbm "$PACKAGE_ZSH" \
  /usr/share/fish/vendor_completions.d/rbm.fish; do
  [[ ! -e "$file" ]] || fail "$file survived the package removal"
done
# Shells remember where they found a command; drop the stale /usr/bin/rbm entry.
hash -r
if command -v rbm >/dev/null 2>&1; then
  fail "rbm is still on PATH after removal"
fi
echo "ok: package removed cleanly"

extract="$(mktemp -d)"
tar -xzf "$TARBALL" -C "$extract"
chmod -R a+rX "$extract"

if ! id tester >/dev/null 2>&1; then
  useradd -m tester 2>/dev/null || adduser -D tester
fi

# Everything install.sh and uninstall.sh do, run once per interpreter.
exercise_installers() {
  local interpreter="$1" label="$2"
  local leftovers=()

  say "[$label] install.sh --system, then uninstall.sh"
  "$interpreter" "$extract/install.sh" --yes >/dev/null ||
    fail "[$label] install.sh --system failed"
  [[ -x /usr/local/bin/rbm ]] || fail "[$label] install.sh did not install the binary"
  for file in "${LOCAL_FILES[@]}"; do
    [[ -f "$file" ]] || fail "[$label] install.sh did not install $file"
    leftovers+=("$file")
  done
  # A plain user runs install.sh --system through sudo, which hands rbm
  # SUDO_USER: the system files must still be root's, not that user's.
  SUDO_USER=tester "$extract/bin/rbm" completions install --system >/dev/null ||
    fail "[$label] the install a user starts through sudo failed"
  for file in "${LOCAL_FILES[@]}"; do
    [[ "$(stat -c '%U %a' "$file")" == "root 644" ]] ||
      fail "[$label] $file is $(stat -c '%U %a' "$file") instead of root 644"
  done
  [[ ! -e /home/tester/.zshenv ]] ||
    fail "[$label] a system install on Linux edited the user's ~/.zshenv"
  echo "ok: system files belong to root"

  expect_generate "[$label] bash, system install" \
    "$(bash --noprofile --norc -c "$(declare -f bash_candidates); bash_candidates")"
  expect_generate "[$label] zsh, system install" "$(zsh -c "$ZSH_REGISTERED; $ZSH_CANDIDATES")"
  expect_generate "[$label] fish, system install" \
    "$(fish -c 'complete --do-complete="rbm completions g"')"

  "$interpreter" "$extract/uninstall.sh" --system --yes >/dev/null ||
    fail "[$label] uninstall.sh --system failed"
  for file in /usr/local/bin/rbm "${leftovers[@]}"; do
    [[ ! -e "$file" ]] || fail "[$label] uninstall.sh left $file behind"
  done
  hash -r
  echo "ok: system install removed"

  say "[$label] install.sh --user from the tarball (zsh login shell)"
  as_tester env SHELL=/bin/zsh "$interpreter" "$extract/install.sh" --user --yes >/dev/null ||
    fail "[$label] install.sh --user failed"
  [[ -x /home/tester/.local/bin/rbm ]] ||
    fail "[$label] the user install did not produce a runnable binary"
  grep -q "rbm >>>" /home/tester/.zshenv ||
    fail "[$label] install.sh did not update ~/.zshenv"
  # rbm itself must be reachable: a new zsh finds it through ~/.local/bin.
  expect_generate "[$label] zsh user" \
    "$(as_tester zsh -c "command -v rbm >/dev/null || exit 9; $ZSH_REGISTERED; $ZSH_CANDIDATES" 2>/dev/null)"

  say "[$label] install.sh --user again (fish login shell, over the zsh install)"
  as_tester env SHELL=/bin/fish "$interpreter" "$extract/install.sh" --user --yes >/dev/null ||
    fail "[$label] the second install.sh --user failed"
  expect_generate "[$label] fish user" "$(as_tester fish -c "$FISH_USER" 2>/dev/null)"

  say "[$label] uninstall.sh restores the user's home"
  as_tester env SHELL=/bin/bash "$interpreter" "$extract/uninstall.sh" --yes >/dev/null ||
    fail "[$label] uninstall.sh --user failed"
  [[ ! -e /home/tester/.local/bin/rbm ]] || fail "[$label] uninstall.sh left the binary behind"
  [[ ! -e /home/tester/.zshenv ]] ||
    fail "[$label] uninstall.sh left ~/.zshenv behind although it only held the rbm block"
  no_block_left
  echo "ok: user install removed"

  say "[$label] root installs for a user (sudo install.sh --user)"
  # The script runs as root here; SUDO_USER names the user the install is for.
  # The user already has a .zshrc of their own, as most zsh users do.
  install -d -m 0755 -o tester -g "$(id -gn tester)" /home/tester
  echo "autoload -Uz compinit && compinit -u" >/home/tester/.zshrc
  chown tester /home/tester/.zshrc
  SUDO_USER=tester SHELL=/bin/zsh "$interpreter" "$extract/install.sh" --user --yes >/dev/null ||
    fail "[$label] the root install for a user failed"
  for file in \
    /home/tester/.local \
    /home/tester/.local/bin/rbm \
    /home/tester/.zshenv \
    /home/tester/.local/share/zsh/site-functions/_rbm; do
    owned_by_tester "$file"
  done
  expect_generate "[$label] zsh user after a root install" \
    "$(as_tester zsh -c "command -v rbm >/dev/null || exit 9; $ZSH_REGISTERED; $ZSH_CANDIDATES" 2>/dev/null)"
  SUDO_USER=tester "$interpreter" "$extract/uninstall.sh" --user --yes >/dev/null ||
    fail "[$label] uninstall.sh as root failed"
  [[ ! -e /home/tester/.local/bin/rbm ]] ||
    fail "[$label] uninstall.sh as root left the binary behind"
  no_block_left
  owned_by_tester /home/tester/.zshrc
  echo "ok: root install for a user removed"

  say "[$label] a dry run changes nothing"
  plan="$("$interpreter" "$extract/install.sh" --dry-run --system)"
  [[ "$plan" == *"[dry-run] install -m 0755"* &&
    "$plan" == *"completions install --system"* ]] ||
    fail "[$label] the dry run printed no plan"
  [[ ! -e /usr/local/bin/rbm ]] || fail "[$label] the dry run installed the binary"
  echo "ok: dry run"
}

exercise_installers bash bash
if [[ -n "${RBM_TEST_BASH:-}" ]]; then
  # shellcheck disable=SC2016 # the code runs in the other bash, where it expands
  version="$("$RBM_TEST_BASH" -c 'echo "${BASH_VERSION%.*}"')"
  "$RBM_TEST_BASH" --version | head -n 1
  exercise_installers "$RBM_TEST_BASH" "bash $version"
fi

say "ALL CHECKS PASSED on $FLAVOR"
