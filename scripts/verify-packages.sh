#!/usr/bin/env bash
# Verify built rbm packages and completions on one distribution.
#
# Runs as root inside a distro container with the release dist/ tree mounted
# read-only at /dist:
#
#   docker run --rm -v "$PWD/dist:/dist:ro" <image> bash scripts/verify-packages.sh <flavor>
#
# Flavors: ubuntu | debian | fedora | arch | alpine
set -euo pipefail

FLAVOR="${1:?flavor required (ubuntu, debian, fedora, arch, alpine)}"
VERSION="$(basename /dist/rbm-v*-linux-x64.tar.gz |
  sed -E 's/^rbm-v(.*)-linux-x64\.tar\.gz$/\1/')"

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

# Compare two files without depending on diffutils being installed.
same_content() {
  [[ "$(sha256sum <"$1")" == "$(sha256sum <"$2")" ]]
}

command -v rbm >/dev/null 2>&1 || fail "rbm is not on PATH"
echo "rbm: $(rbm --version)"

say "system completion files match rbm's own layout"
# A staged install recomputes the paths for this distribution without touching
# the system; they must be exactly the files the package installed.
rm -rf /tmp/rbm-stage
rbm completions install --system --root /tmp/rbm-stage --quiet
staged="$(cd /tmp/rbm-stage && find usr -type f | sort)"
[[ "$(printf '%s\n' "$staged" | wc -l)" == 3 ]] ||
  fail "expected three completion files, staged: $staged"
while IFS= read -r file; do
  [[ -f "/$file" ]] || fail "the package did not install /$file"
  same_content "/tmp/rbm-stage/$file" "/$file" || fail "/$file differs from a fresh install"
  echo "ok: /$file"
done <<<"$staged"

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
  ubuntu | debian) dpkg -r rbm >/dev/null ;;
  fedora) rpm -e rbm >/dev/null ;;
  arch) pacman -R --noconfirm rbm >/dev/null ;;
  alpine) apk del rbm >/dev/null ;;
esac
while IFS= read -r file; do
  [[ ! -e "/$file" ]] || fail "/$file survived the package removal"
done <<<"$staged"
# Shells remember where they found a command; drop the stale /usr/bin/rbm entry.
hash -r
if command -v rbm >/dev/null 2>&1; then
  fail "rbm is still on PATH after removal"
fi
echo "ok: package removed cleanly"

say "user install from the tarball (zsh login shell)"
if ! id tester >/dev/null 2>&1; then
  useradd -m tester 2>/dev/null || adduser -D tester
fi
extract="$(mktemp -d)"
tar -xzf "/dist/rbm-v$VERSION-linux-x64.tar.gz" -C "$extract"
chmod -R a+rX "$extract"
as_tester env SHELL=/bin/zsh bash "$extract/install.sh" --user --yes >/dev/null
as_tester /home/tester/.local/bin/rbm --version >/dev/null ||
  fail "the user install did not produce a runnable binary"
grep -q "rbm >>>" /home/tester/.zshrc || fail "install.sh did not update ~/.zshrc"
block="$(sed -n '/# >>> rbm >>>/,/# <<< rbm <<</p' /home/tester/.zshrc)"

# A user who already ran compinit before the installer's block: registration
# must happen explicitly instead of relying on a later compinit scan.
{
  echo "autoload -Uz compinit && compinit -u"
  printf '%s\n' "$block"
} >/home/tester/.zshrc
chown tester /home/tester/.zshrc
expect_generate "zsh user (compinit before the block)" \
  "$(as_tester zsh -i -c "_rbm; $ZSH_CANDIDATES" 2>/dev/null)"

# A user whose compinit runs after the block (oh-my-zsh for example): the
# completion must be found through fpath.
{
  printf '%s\n' "$block"
  echo "autoload -Uz compinit && compinit -u"
} >/home/tester/.zshrc
chown tester /home/tester/.zshrc
expect_generate "zsh user (compinit after the block)" \
  "$(as_tester zsh -i -c "_rbm; $ZSH_CANDIDATES" 2>/dev/null)"

say "user install from the tarball (fish login shell)"
as_tester env SHELL=/bin/fish bash "$extract/install.sh" --user --yes >/dev/null
expect_generate "fish user" "$(as_tester fish -c "$FISH_USER" 2>/dev/null)"

say "uninstall.sh restores the user's home"
as_tester env SHELL=/bin/bash bash "$extract/uninstall.sh" --yes >/dev/null
[[ ! -e /home/tester/.local/bin/rbm ]] || fail "uninstall.sh left the binary behind"
if [[ -e /home/tester/.zshrc ]] && grep -q "rbm >>>" /home/tester/.zshrc; then
  fail "uninstall.sh left the zsh block behind"
fi
echo "ok: user install removed"

say "root installs for a user (sudo ./install.sh --user)"
# The script runs as root here; SUDO_USER names the user the install is for.
# The user already has compinit in ~/.zshrc, as most zsh users do.
install -d -m 0755 -o tester -g "$(id -gn tester)" /home/tester
echo "autoload -Uz compinit && compinit -u" >/home/tester/.zshrc
chown tester /home/tester/.zshrc
SUDO_USER=tester SHELL=/bin/zsh bash "$extract/install.sh" --user --yes >/dev/null
owned_by_tester() {
  [[ "$(stat -c '%U' "$1")" == tester ]]
}
owned_by_tester /home/tester/.local/bin/rbm || fail "the binary is not owned by the user"
owned_by_tester /home/tester/.zshrc || fail "the zsh startup file is no longer owned by the user"
grep -q "rbm >>>" /home/tester/.zshrc || fail "install.sh did not update ~/.zshrc as root"
expect_generate "zsh user after a root install" \
  "$(as_tester zsh -i -c "_rbm; $ZSH_CANDIDATES" 2>/dev/null)"
SUDO_USER=tester bash "$extract/uninstall.sh" --user --yes >/dev/null
[[ ! -e /home/tester/.local/bin/rbm ]] || fail "uninstall.sh as root left the binary behind"
if grep -q "rbm >>>" /home/tester/.zshrc 2>/dev/null; then
  fail "uninstall.sh as root left the zsh block behind"
fi
owned_by_tester /home/tester/.zshrc || fail "the zsh startup file is no longer owned by the user"
echo "ok: root install for a user removed"

say "ALL CHECKS PASSED on $FLAVOR"
