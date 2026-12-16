#!/usr/bin/env bash
# Install an extracted rbm Linux release, or bootstrap it from GitHub Releases.
set -euo pipefail

REPOSITORY="unnc-aim/rbm"
# Release index. Set RBM_RELEASES_URL to install from a GitHub mirror or a local cache.
RELEASES_URL="${RBM_RELEASES_URL:-https://github.com/$REPOSITORY/releases}"
RELEASE_BASE="$RELEASES_URL/download"
SYSTEM_BIN_DIR="/usr/local/bin"
USER_BIN_DIR=".local/bin"
USER_ZSH_DIR=".local/share/zsh/site-functions"
RC_BEGIN="# >>> rbm >>>"
RC_END="# <<< rbm <<<"

SCOPE=""
VERSION=""
ROOT=""
INSTALL_COMPLETIONS=true
MODIFY_RC=true
ASSUME_YES=false
DRY_RUN=false
BOOTSTRAP_DIR=""
FORWARD_ARGS=()
ANSWER=""
SOURCE_BIN=""
PACKAGE_VERSION="rbm (unknown version)"
BIN_DIR=""
BIN_PATH=""
TARGET_USER=""
TARGET_HOME=""

cleanup() {
  if [[ -n "$BOOTSTRAP_DIR" ]]; then
    rm -rf -- "$BOOTSTRAP_DIR"
  fi
}
trap cleanup EXIT

usage() {
  cat <<'EOF'
Usage: install.sh [options]

Installs rbm system-wide under /usr/local by default, together with the
shell completions that make `rbm <Tab>` work. Without a local release
package next to this script, the latest GitHub release is downloaded and
verified first.

Options:
  --system            Install for all users under /usr/local (default)
  --user              Install for the current user under ~/.local
  --no-completions    Do not install shell completion files
  --no-modify-rc      Never edit shell startup files
  --version TAG       Install a specific release tag (default: latest)
  --root DIR          Stage everything under DIR instead of the real root
  --yes               Accept the defaults without prompting
  --dry-run           Print the planned steps without changing anything
  -h, --help          Show this help

Environment:
  RBM_RELEASES_URL    Release index to download from (default: GitHub)
EOF
}

fail() {
  echo "Error: $*" >&2
  exit 1
}

ok() {
  $DRY_RUN || echo "[OK] $*"
}

run() {
  if $DRY_RUN; then
    echo "[dry-run] $*"
  else
    "$@"
  fi
}

# Run a command with root privileges when the installer itself does not have
# them. A staged install (--root) writes below a user-owned directory instead.
privileged() {
  if ((EUID == 0)) || [[ -n "$ROOT" ]]; then
    run "$@"
  elif command -v sudo >/dev/null 2>&1; then
    run sudo "$@"
  else
    fail "root privileges are required for a system-wide install; rerun with sudo or choose --user"
  fi
}

# Run a command as the target user when root installs for the user who ran sudo.
as_target_user() {
  local command
  if ((EUID == 0)) && [[ -n "$TARGET_USER" ]]; then
    if command -v runuser >/dev/null 2>&1; then
      run runuser -u "$TARGET_USER" -- env HOME="$TARGET_HOME" "$@"
    else
      # Alpine and other minimal systems ship `su` instead of `runuser`.
      printf -v command '%q ' "$@"
      run su "$TARGET_USER" -s /bin/bash -c "HOME=$TARGET_HOME $command"
    fi
  else
    run "$@"
  fi
}

# Read one answer into ANSWER, falling back to `default`. When stdin is not a
# terminal (curl ... | bash) the question is asked on the controlling terminal.
ask() {
  local prompt="$1" default="$2"
  ANSWER=""
  if [[ -t 0 ]]; then
    read -r -p "$prompt " ANSWER || ANSWER=""
  elif { : </dev/tty; } 2>/dev/null; then
    read -r -p "$prompt " ANSWER </dev/tty >/dev/tty 2>/dev/tty || ANSWER=""
    echo
  fi
  [[ -n "$ANSWER" ]] || ANSWER="$default"
}

ask_yes_no() {
  ask "$1 [Y/n]" "y"
  case "$ANSWER" in
    y|yes) ANSWER=true ;;
    n|no) ANSWER=false ;;
    *) fail "please answer y or n" ;;
  esac
}

can_prompt() {
  ! $ASSUME_YES && ! $DRY_RUN && { [[ -t 0 ]] || { : </dev/tty; } 2>/dev/null; }
}

download_file() {
  local url="$1" destination="$2"

  if command -v curl >/dev/null 2>&1; then
    curl --fail --location --silent --show-error \
      --retry 3 --retry-delay 1 \
      --user-agent "rbm-installer" \
      --output "$destination" \
      "$url"
  elif command -v wget >/dev/null 2>&1; then
    wget --quiet --https-only --tries=3 --timeout=30 \
      --user-agent="rbm-installer" \
      --output-document="$destination" \
      "$url"
  else
    fail "curl or wget is required to download an rbm release"
  fi
}

# Follow /releases/latest to find the newest published tag.
resolve_latest_release_tag() {
  local final_url=""

  if command -v curl >/dev/null 2>&1; then
    final_url="$(
      curl --fail --location --silent --show-error \
        --retry 3 --retry-delay 1 \
        --user-agent "rbm-installer" \
        --output /dev/null \
        --write-out '%{url_effective}' \
        "$RELEASES_URL/latest"
    )" || fail "failed to resolve the latest rbm release from $RELEASES_URL/latest"
  elif command -v wget >/dev/null 2>&1; then
    local response
    response="$(
      wget --server-response \
        --max-redirect=10 --tries=3 --timeout=30 \
        --user-agent="rbm-installer" \
        --output-document=/dev/null \
        "$RELEASES_URL/latest" 2>&1
    )" || {
      printf '%s\n' "$response" >&2
      fail "failed to resolve the latest rbm release"
    }
    final_url="$(
      printf '%s\n' "$response" |
        awk 'tolower($1) == "location:" { url = $2 } END { sub(/\r$/, "", url); print url }'
    )"
  else
    fail "curl or wget is required to resolve the latest rbm release"
  fi

  final_url="${final_url%/}"
  case "$final_url" in
    "$RELEASES_URL/tag/"*) ;;
    *) fail "the release index returned an unexpected latest-release URI: $final_url" ;;
  esac

  printf '%s\n' "${final_url##*/}"
}

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print tolower($1)}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print tolower($1)}'
  else
    fail "sha256sum or shasum is required to verify the downloaded release"
  fi
}

has_release_layout() {
  local root="$1"
  [[ -n "$root" &&
     -f "$root/bin/rbm" &&
     -f "$root/install.sh" &&
     -f "$root/uninstall.sh" ]]
}

# Pass the caller's options to the installer shipped inside the release
# archive. The requested version has already been resolved here.
forward_arguments() {
  local skip_next=false argument
  FORWARD_ARGS=()
  for argument in "$@"; do
    if $skip_next; then
      skip_next=false
      continue
    fi
    case "$argument" in
      --version) skip_next=true ;;
      --version=*) ;;
      *) FORWARD_ARGS+=("$argument") ;;
    esac
  done
}

bootstrap_online() {
  command -v tar >/dev/null 2>&1 || fail "tar is required to extract the release"

  BOOTSTRAP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/rbm-bootstrap.XXXXXX")"

  local tag asset archive checksums expected
  echo "No local release package found; downloading rbm for Linux $ARCH ..."
  if [[ -n "$VERSION" ]]; then
    tag="$VERSION"
  else
    tag="$(resolve_latest_release_tag)"
  fi
  [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] ||
    fail "'$tag' is not a valid rbm release tag"

  asset="rbm-$tag-linux-$ARCH.tar.gz"
  archive="$BOOTSTRAP_DIR/$asset"
  checksums="$BOOTSTRAP_DIR/SHA256SUMS"
  download_file "$RELEASE_BASE/$tag/SHA256SUMS" "$checksums" ||
    fail "failed to download SHA256SUMS for $tag; is it a published release tag?"
  download_file "$RELEASE_BASE/$tag/$asset" "$archive" ||
    fail "failed to download $asset"

  expected="$(awk -v asset="$asset" '$2 == asset { print tolower($1); exit }' "$checksums")"
  [[ -n "$expected" ]] || fail "SHA256SUMS does not list $asset"
  [[ "$(sha256_of "$archive")" == "$expected" ]] ||
    fail "the downloaded archive failed SHA-256 verification"
  ok "Verified $asset."

  mkdir -p -- "$BOOTSTRAP_DIR/release"
  tar -xzf "$archive" -C "$BOOTSTRAP_DIR/release"
  has_release_layout "$BOOTSTRAP_DIR/release" ||
    fail "the downloaded archive does not contain a valid rbm release layout"
  # A root bootstrap may later hand files to the user who ran sudo.
  ((EUID != 0)) || chmod -R a+rX "$BOOTSTRAP_DIR"

  # The installer shipped with the release knows its own layout.
  forward_arguments "$@"
  bash "$BOOTSTRAP_DIR/release/install.sh" ${FORWARD_ARGS[@]+"${FORWARD_ARGS[@]}"}
  exit $?
}

resolve_paths() {
  if [[ "$SCOPE" == "system" ]]; then
    BIN_DIR="$SYSTEM_BIN_DIR"
  else
    if [[ -n "${SUDO_USER:-}" && "${SUDO_USER}" != "root" ]]; then
      TARGET_USER="$SUDO_USER"
      TARGET_HOME="$(getent passwd "$TARGET_USER" | cut -d: -f6)" || TARGET_HOME=""
      [[ -n "$TARGET_HOME" ]] || fail "could not find the home directory of $TARGET_USER"
    else
      TARGET_HOME="$HOME"
    fi
    BIN_DIR="$TARGET_HOME/$USER_BIN_DIR"
  fi
  BIN_PATH="$ROOT$BIN_DIR/rbm"
}

# The startup file that the login shell actually reads.
startup_file() {
  local candidate
  case "$1" in
    zsh) printf '%s\n' "$TARGET_HOME/.zshrc" ;;
    fish) printf '%s\n' "$TARGET_HOME/.config/fish/config.fish" ;;
    *)
      for candidate in .bash_profile .bash_login .profile; do
        if [[ -f "$TARGET_HOME/$candidate" ]]; then
          printf '%s\n' "$TARGET_HOME/$candidate"
          return
        fi
      done
      printf '%s\n' "$TARGET_HOME/.profile"
      ;;
  esac
}

# Shell code that puts ~/.local/bin on PATH and, for zsh, registers the user
# completion file. Every line is safe to run again on each shell start.
startup_block() {
  local shell="$1" with_completions="$2"
  if [[ "$shell" == zsh ]] && $with_completions; then
    cat <<EOF
case " \$fpath " in *" \$HOME/$USER_ZSH_DIR "*) ;; *) fpath=(\$HOME/$USER_ZSH_DIR \$fpath) ;; esac
if (( \$+functions[compinit] )); then
  autoload -Uz _rbm
  compdef _rbm rbm
fi
EOF
  fi
  if [[ "$shell" == fish ]]; then
    echo "fish_add_path \"\$HOME/$USER_BIN_DIR\""
  else
    cat <<EOF
case ":\$PATH:" in *":\$HOME/$USER_BIN_DIR:"*) ;; *) export PATH="\$HOME/$USER_BIN_DIR:\$PATH" ;; esac
EOF
  fi
}

configure_shell_startup() {
  [[ "$SCOPE" == "user" ]] && $MODIFY_RC && [[ -z "$ROOT" ]] || return 0

  local login_shell file content group mode
  login_shell="$(basename "${SHELL:-/bin/bash}")"
  file="$(startup_file "$login_shell")"
  if $DRY_RUN; then
    echo "[dry-run] update $file"
    return 0
  fi

  # Compose the new file beside the target: keep everything the user already
  # has, drop a block from an earlier run, then append the block once.
  content="$(mktemp "${TMPDIR:-/tmp}/rbm-startup.XXXXXX")"
  if [[ -f "$file" ]]; then
    awk -v begin="$RC_BEGIN" -v end="$RC_END" '
      $0 == begin { skipping = 1; next }
      $0 == end { skipping = 0; next }
      !skipping
    ' "$file" > "$content"
  fi
  # Reinstalls must not pile up blank lines before the block.
  sed -i -e ':a' -e '/^[[:space:]]*$/{$d;N;ba' -e '}' "$content"
  {
    echo
    echo "$RC_BEGIN"
    startup_block "$login_shell" $INSTALL_COMPLETIONS
    echo "$RC_END"
  } >> "$content"
  mode="$(stat -c '%a' "$file" 2>/dev/null || echo 644)"

  if [[ -n "$TARGET_USER" ]]; then
    # Writing as root must leave the file owned by the user it belongs to.
    group="$(id -gn "$TARGET_USER")"
    [[ -d "$(dirname -- "$file")" ]] ||
      install -d -m 0755 -o "$TARGET_USER" -g "$group" "$(dirname -- "$file")"
    install -m "$mode" -o "$TARGET_USER" -g "$group" "$content" "$file"
  else
    mkdir -p -- "$(dirname -- "$file")"
    cat "$content" > "$file"
    chmod "$mode" "$file" 2>/dev/null || true
  fi
  rm -f -- "$content"
  ok "Updated $file so rbm is on PATH."
}

install_binary() {
  if [[ "$SCOPE" == "system" ]]; then
    privileged mkdir -p -- "$ROOT$SYSTEM_BIN_DIR"
    privileged install -m 0755 "$SOURCE_BIN" "$BIN_PATH"
  else
    as_target_user mkdir -p -- "$(dirname -- "$BIN_PATH")"
    as_target_user install -m 0755 "$SOURCE_BIN" "$BIN_PATH"
  fi
  ok "Installed $PACKAGE_VERSION to $BIN_PATH."
}

install_completions() {
  local arguments=(completions install "--$SCOPE")
  [[ -z "$ROOT" ]] || arguments+=(--root "$ROOT")
  if [[ "$SCOPE" == "system" ]]; then
    privileged "$BIN_PATH" "${arguments[@]}"
  else
    as_target_user "$BIN_PATH" "${arguments[@]}"
  fi
}

print_plan() {
  echo "Plan:"
  if [[ "$SCOPE" == "system" ]]; then
    echo "  Scope:         all users ($SYSTEM_BIN_DIR)"
  else
    echo "  Scope:         current user (~/$USER_BIN_DIR)"
  fi
  if $INSTALL_COMPLETIONS; then
    echo "  Completions:   bash, zsh, fish"
  else
    echo "  Completions:   skipped"
  fi
  if [[ "$SCOPE" == "user" ]] && $MODIFY_RC && [[ -z "$ROOT" ]]; then
    echo "  Startup file:  $(startup_file "$(basename "${SHELL:-/bin/bash}")")"
  else
    echo "  Startup file:  unchanged"
  fi
  [[ -z "$ROOT" ]] || echo "  Staged under:  $ROOT"
}

run_wizard() {
  echo "=== rbm installer ==="
  echo "Version: $PACKAGE_VERSION"
  echo
  if ! can_prompt; then
    [[ -n "$SCOPE" ]] || SCOPE="system"
    return
  fi

  if [[ -z "$SCOPE" ]]; then
    echo "Install rbm for:"
    echo "  1) All users    -> $SYSTEM_BIN_DIR (default, uses sudo)"
    echo "  2) Current user -> ~/$USER_BIN_DIR"
    ask "Choose [1/2]:" "1"
    case "$ANSWER" in
      1|s|system) SCOPE="system" ;;
      2|u|user) SCOPE="user" ;;
      *) fail "invalid choice '$ANSWER'" ;;
    esac
  fi
  if $INSTALL_COMPLETIONS; then
    ask_yes_no "Install shell completions for bash, zsh, and fish?"
    INSTALL_COMPLETIONS=$ANSWER
  fi
  resolve_paths
  if [[ "$SCOPE" == "user" ]] && $MODIFY_RC; then
    ask_yes_no "Update $(startup_file "$(basename "${SHELL:-/bin/bash}")") so rbm is on PATH?"
    MODIFY_RC=$ANSWER
  fi

  echo
  print_plan
  echo
  ask_yes_no "Proceed?"
  if ! $ANSWER; then
    echo "Aborted: nothing was changed."
    exit 0
  fi
}

print_next_steps() {
  echo
  echo "=== Installation complete ==="
  echo "Binary:      $BIN_PATH"
  echo "Verify:      rbm --version"
  if ! $INSTALL_COMPLETIONS; then
    echo "Completions: skipped (--no-completions)"
    return
  fi
  echo "Completions: bash, zsh, fish"
  case "$(basename "${SHELL:-/bin/bash}")" in
    zsh)
      echo "Completion:  open a new zsh (or run 'exec zsh') to load it."
      ;;
    fish)
      echo "Completion:  open a new fish (or run 'exec fish') to load it."
      ;;
    *)
      if [[ -f /usr/share/bash-completion/bash_completion || -f /etc/bash_completion ]]; then
        echo "Completion:  already active; type rbm and press Tab."
      else
        echo "Completion:  install the 'bash-completion' package to enable Tab completion."
      fi
      ;;
  esac
  case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) echo "PATH:        open a new shell so $BIN_DIR is on PATH." ;;
  esac
}

ORIGINAL_ARGS=("$@")
while (($# > 0)); do
  case "$1" in
    --system)
      SCOPE="system"
      ;;
    --user)
      SCOPE="user"
      ;;
    --no-completions)
      INSTALL_COMPLETIONS=false
      ;;
    --no-modify-rc)
      MODIFY_RC=false
      ;;
    --version)
      [[ $# -ge 2 ]] || fail "--version needs a release tag"
      VERSION="$2"
      shift
      ;;
    --version=*)
      VERSION="${1#--version=}"
      ;;
    --root)
      [[ $# -ge 2 ]] || fail "--root needs a directory"
      ROOT="${2%/}"
      shift
      ;;
    --root=*)
      ROOT="${1#--root=}"
      ROOT="${ROOT%/}"
      ;;
    --yes|-y)
      ASSUME_YES=true
      ;;
    --dry-run)
      DRY_RUN=true
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      fail "unknown option '$1' (use --help)"
      ;;
  esac
  shift
done

[[ "$(uname -s)" == "Linux" ]] || fail "this installer only supports Linux"
case "$(uname -m)" in
  x86_64|amd64) ARCH="x64" ;;
  aarch64|arm64) ARCH="arm64" ;;
  *) fail "no rbm release matches the $(uname -m) architecture" ;;
esac

SCRIPT_SOURCE="${BASH_SOURCE[0]:-}"
if [[ -n "$SCRIPT_SOURCE" && -f "$SCRIPT_SOURCE" ]]; then
  SCRIPT_DIR="$(cd -- "$(dirname -- "$SCRIPT_SOURCE")" && pwd -P)"
else
  # Piped straight into a shell (curl ... | bash): there is no local package.
  SCRIPT_DIR=""
fi

if ! has_release_layout "$SCRIPT_DIR"; then
  bootstrap_online ${ORIGINAL_ARGS[@]+"${ORIGINAL_ARGS[@]}"}
fi

SOURCE_BIN="$SCRIPT_DIR/bin/rbm"
PACKAGE_VERSION="$("$SOURCE_BIN" --version 2>/dev/null || echo "rbm (unknown version)")"

# Two copies on PATH would shadow each other; packages own their own files.
if command -v rbm >/dev/null 2>&1 && command -v dpkg-query >/dev/null 2>&1; then
  if dpkg-query -S "$(command -v rbm)" >/dev/null 2>&1; then
    echo "note: rbm at $(command -v rbm) is owned by a dpkg package; remove that package to avoid two copies."
  fi
fi

resolve_paths
run_wizard
resolve_paths

echo
if $DRY_RUN; then
  echo "=== Dry run: nothing was changed ==="
else
  echo "Installing rbm ..."
fi
install_binary
if $INSTALL_COMPLETIONS; then
  install_completions
fi
configure_shell_startup

if $DRY_RUN; then
  exit 0
fi
print_next_steps
