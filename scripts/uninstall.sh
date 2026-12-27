#!/usr/bin/env bash
# Remove an rbm installation created by install.sh.
#
# Runs on Linux distributions and on macOS with the stock bash and BSD tools.
# `rbm set completion uninstall` takes care of the completion files and of the
# startup-file blocks; this script removes the binary around it.

# `sh uninstall.sh` cannot read what follows; switch to bash before any of it.
if [ -z "${BASH_VERSION:-}" ]; then
  if [ -f "$0" ] && command -v bash >/dev/null 2>&1; then
    exec bash "$0" "$@"
  fi
  echo "error: run this script with bash (bash uninstall.sh)" >&2
  exit 1
fi
set -euo pipefail

SYSTEM_BIN_DIR="/usr/local/bin"
USER_BIN_DIR=".local/bin"

SCOPE=""
ROOT=""
ASSUME_YES=false
ANSWER=""
# Set when root removes the install of the user who ran sudo.
TARGET_USER=""
TARGET_HOME="$HOME"

usage() {
  cat <<'EOF'
Usage: uninstall.sh [options]

Removes the rbm binary, its shell completion files, and the startup file
blocks added by install.sh. Without --system or --user the scope of the
existing installation is detected. Works on Linux and macOS.

Options:
  --system            Remove the system-wide install under /usr/local
  --user              Remove the current user's install under ~/.local
  --yes               Do not ask for confirmation
  --root DIR          Operate under a staged root instead of the real root
  -h, --help          Show this help
EOF
}

# The two kinds of line Cargo prints: `error:` in bright red on a terminal,
# and a status verb right-aligned in twelve columns in bright green.
fail() {
  if [[ -t 2 && -z "${NO_COLOR:-}" ]]; then
    printf '\033[1m\033[91m%s\033[0m: %s\n' "error" "$*" >&2
  else
    printf 'error: %s\n' "$*" >&2
  fi
  exit 1
}

status() {
  if [[ -t 1 && -z "${NO_COLOR:-}" ]]; then
    printf '\033[1m\033[92m%12s\033[0m %s\n' "$1" "$2"
  else
    printf '%12s %s\n' "$1" "$2"
  fi
}

run() {
  "$@"
}

privileged() {
  if ((EUID == 0)) || [[ -n "$ROOT" ]]; then
    run "$@"
  elif command -v sudo >/dev/null 2>&1; then
    run sudo "$@"
  else
    fail "root privileges are required; rerun with sudo"
  fi
}

ask_yes_no() {
  local prompt="$1"
  ANSWER=""
  if $ASSUME_YES; then
    ANSWER=y
  elif [[ -t 0 ]]; then
    read -r -p "$prompt [y/N] " ANSWER || ANSWER=""
  elif { : </dev/tty; } 2>/dev/null; then
    read -r -p "$prompt [y/N] " ANSWER </dev/tty >/dev/tty 2>/dev/tty || ANSWER=""
    echo
  fi
  [[ "$ANSWER" =~ ^(y|yes)$ ]]
}

# The home directory of a user, through the password database on every platform.
user_home() {
  local home
  home="$(eval echo "~$1")"
  [[ "$home" != "~$1" ]] || fail "could not find the home directory of $1"
  printf '%s\n' "$home"
}

# Package managers own the files they installed. Prints how to remove the package.
package_owner() {
  local file="$1"
  if command -v dpkg-query >/dev/null 2>&1 && dpkg-query -S "$file" >/dev/null 2>&1; then
    echo "apt remove rbm"
  elif command -v rpm >/dev/null 2>&1 && rpm -qf "$file" >/dev/null 2>&1; then
    echo "dnf remove rbm"
  elif command -v pacman >/dev/null 2>&1 && pacman -Qo "$file" >/dev/null 2>&1; then
    echo "pacman -R rbm"
  elif command -v apk >/dev/null 2>&1 && apk info --who-owns "$file" >/dev/null 2>&1; then
    echo "apk del rbm"
  else
    return 1
  fi
}

while (($# > 0)); do
  case "$1" in
    --system) SCOPE="system" ;;
    --user) SCOPE="user" ;;
    --yes | -y) ASSUME_YES=true ;;
    --root)
      [[ $# -ge 2 ]] || fail "--root needs a directory"
      ROOT="${2%/}"
      shift
      ;;
    --root=*)
      ROOT="${1#--root=}"
      ROOT="${ROOT%/}"
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *) fail "unknown option '$1' (use --help)" ;;
  esac
  shift
done

if [[ -n "${SUDO_USER:-}" && "${SUDO_USER}" != "root" ]] && ((EUID == 0)); then
  TARGET_USER="$SUDO_USER"
  TARGET_HOME="$(user_home "$TARGET_USER")"
fi

SYSTEM_BIN="$ROOT$SYSTEM_BIN_DIR/rbm"
USER_BIN="$ROOT$TARGET_HOME/$USER_BIN_DIR/rbm"
if [[ -z "$SCOPE" ]]; then
  if [[ -x "$SYSTEM_BIN" ]]; then
    SCOPE="system"
  elif [[ -x "$USER_BIN" ]]; then
    SCOPE="user"
  else
    echo "rbm is not installed at $SYSTEM_BIN_DIR/rbm or ~/$USER_BIN_DIR/rbm."
    if command -v rbm >/dev/null 2>&1; then
      echo "Found rbm at $(command -v rbm); remove it with the tool that installed it."
    fi
    exit 0
  fi
fi

if [[ "$SCOPE" == "system" ]]; then
  BIN="$SYSTEM_BIN"
else
  BIN="$USER_BIN"
fi
if [[ ! -x "$BIN" ]]; then
  echo "rbm is not installed at $BIN; nothing to do."
  exit 0
fi

if owner="$(package_owner "$BIN")"; then
  fail "$BIN is owned by a package; remove it with '$owner' instead"
fi

ask_yes_no "Remove $BIN, its shell completions, and the rbm startup file blocks?" || {
  echo "Aborted: nothing was changed."
  exit 0
}

if [[ "$SCOPE" == "system" ]]; then
  privileged "$BIN" set completion uninstall --global ${ROOT:+--root "$ROOT"}
  privileged rm -f -- "$BIN"
else
  # rbm resolves the user it uninstalls for itself: whoever ran sudo.
  run "$BIN" set completion uninstall --user ${ROOT:+--root "$ROOT"}
  rm -f -- "$BIN"
  rmdir "$(dirname -- "$BIN")" 2>/dev/null || true
fi
status Removed "$BIN"
