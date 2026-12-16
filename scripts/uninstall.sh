#!/usr/bin/env bash
# Remove an rbm installation created by install.sh.
set -euo pipefail

SYSTEM_BIN_DIR="/usr/local/bin"
USER_BIN_DIR=".local/bin"
RC_BEGIN="# >>> rbm >>>"
RC_END="# <<< rbm <<<"

SCOPE=""
ROOT=""
ASSUME_YES=false
ANSWER=""
TARGET_USER=""
TARGET_HOME="$HOME"

usage() {
  cat <<'EOF'
Usage: uninstall.sh [options]

Removes the rbm binary, its shell completion files, and the startup file
block added by install.sh. Without --system or --user the scope of the
existing installation is detected.

Options:
  --system            Remove the system-wide install under /usr/local
  --user              Remove the current user's install under ~/.local
  --yes               Do not ask for confirmation
  --root DIR          Operate under a staged root instead of the real root
  -h, --help          Show this help
EOF
}

fail() {
  echo "Error: $*" >&2
  exit 1
}

ok() {
  echo "[OK] $*"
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

# Run a command as the target user when root acts for the user who ran sudo.
as_target_user() {
  local command
  if ((EUID == 0)) && [[ -n "$TARGET_USER" ]]; then
    if command -v runuser >/dev/null 2>&1; then
      run runuser -u "$TARGET_USER" -- env HOME="$TARGET_HOME" "$@"
    else
      printf -v command '%q ' "$@"
      run su "$TARGET_USER" -s /bin/bash -c "HOME=$TARGET_HOME $command"
    fi
  else
    run "$@"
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

# Delete the block this installer owns from a startup file.
remove_startup_block() {
  local file="$1"
  if [[ ! -f "$file" ]] || ! grep -qF -- "$RC_BEGIN" "$file"; then
    return 0
  fi
  local content group mode
  content="$(mktemp "${TMPDIR:-/tmp}/rbm-uninstall.XXXXXX")"
  awk -v begin="$RC_BEGIN" -v end="$RC_END" '
    $0 == begin { skipping = 1; next }
    $0 == end { skipping = 0; next }
    !skipping
  ' "$file" > "$content"
  sed -i -e ':a' -e '/^[[:space:]]*$/{$d;N;ba' -e '}' "$content"
  mode="$(stat -c '%a' "$file" 2>/dev/null || echo 644)"
  if [[ ! -s "$content" ]]; then
    # Nothing of the user's own was left, so the installer created this file.
    rm -f -- "$file"
  elif [[ -n "$TARGET_USER" ]]; then
    group="$(id -gn "$TARGET_USER")"
    install -m "$mode" -o "$TARGET_USER" -g "$group" "$content" "$file"
  else
    cat "$content" > "$file"
    chmod "$mode" "$file" 2>/dev/null || true
  fi
  rm -f -- "$content"
  ok "Removed the rbm block from $file."
}

while (($# > 0)); do
  case "$1" in
    --system) SCOPE="system" ;;
    --user) SCOPE="user" ;;
    --yes|-y) ASSUME_YES=true ;;
    --root)
      [[ $# -ge 2 ]] || fail "--root needs a directory"
      ROOT="${2%/}"
      shift
      ;;
    --root=*)
      ROOT="${1#--root=}"
      ROOT="${ROOT%/}"
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *) fail "unknown option '$1' (use --help)" ;;
  esac
  shift
done

if [[ -n "${SUDO_USER:-}" && "${SUDO_USER}" != "root" ]] && ((EUID == 0)); then
  TARGET_USER="$SUDO_USER"
  TARGET_HOME="$(getent passwd "$TARGET_USER" | cut -d: -f6)" || TARGET_HOME=""
  [[ -n "$TARGET_HOME" ]] || fail "could not find the home directory of $TARGET_USER"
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

# Package managers own the files they installed.
if command -v dpkg-query >/dev/null 2>&1 && dpkg-query -S "$BIN" >/dev/null 2>&1; then
  fail "$BIN is owned by a dpkg package; remove it with 'apt remove rbm' instead"
fi
if command -v rpm >/dev/null 2>&1 && rpm -qf "$BIN" >/dev/null 2>&1; then
  fail "$BIN is owned by an rpm package; remove it with 'dnf remove rbm' instead"
fi

ask_yes_no "Remove $BIN, its shell completions, and the rbm startup block?" ||
  {
    echo "Aborted: nothing was changed."
    exit 0
  }

if [[ "$SCOPE" == "system" ]]; then
  privileged "$BIN" completions uninstall --system ${ROOT:+--root "$ROOT"}
  privileged rm -f -- "$BIN"
else
  as_target_user "$BIN" completions uninstall --user ${ROOT:+--root "$ROOT"}
  as_target_user rm -f -- "$BIN"
  as_target_user rmdir --ignore-fail-on-non-empty "$(dirname -- "$BIN")"
  if [[ -z "$ROOT" ]]; then
    remove_startup_block "$TARGET_HOME/.zshrc"
    remove_startup_block "$TARGET_HOME/.config/fish/config.fish"
    for startup in .bash_profile .bash_login .profile; do
      remove_startup_block "$TARGET_HOME/$startup"
    done
  fi
fi
ok "Uninstalled rbm."
