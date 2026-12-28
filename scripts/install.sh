#!/usr/bin/env bash
# Install an extracted rbm release, or bootstrap it from GitHub Releases.
#
# Runs on Linux distributions and on macOS with only the stock tools: Apple's
# bash 3.2 and the BSD userland. Everything shell-specific (completion files,
# startup-file hooks) is done by `rbm set completion install`, so this script only
# has to download, verify, place the binary, and ask what the user wants.

# `sh install.sh` cannot read what follows; switch to bash before any of it.
if [ -z "${BASH_VERSION:-}" ]; then
  if [ -f "$0" ] && command -v bash >/dev/null 2>&1; then
    exec bash "$0" "$@"
  fi
  echo "error: run the installer with bash (bash install.sh, or curl ... | bash)" >&2
  exit 1
fi
set -euo pipefail

REPOSITORY="unnc-aim/rbm"
# Release index. Set RBM_RELEASES_URL to install from a GitHub mirror or a local cache.
RELEASES_URL="${RBM_RELEASES_URL:-https://github.com/$REPOSITORY/releases}"
RELEASE_BASE="$RELEASES_URL/download"
SYSTEM_BIN_DIR="/usr/local/bin"
USER_BIN_DIR=".local/bin"
SUPPORTED_SHELLS="bash zsh fish"

OS=""
ARCH=""
SCOPE=""
SHELLS=""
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
# Set when root installs for the user who ran sudo.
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
verified first. Works on Linux and macOS.

Options:
  --system            Install for all users under /usr/local (default)
  --user              Install for the current user under ~/.local
  --no-completions    Do not install shell completion files
  --no-modify-rc      Never edit shell startup files
  --shell SHELL       Configure only this shell: bash, zsh, or fish.
                      May be repeated; defaults to the installed shells
  --version TAG       Install a specific release tag (default: latest)
  --root DIR          Stage everything under DIR instead of the real root
  --yes               Accept the defaults without prompting
  --dry-run           Print the planned steps without changing anything
  -h, --help          Show this help

Environment:
  RBM_RELEASES_URL    Release index to download from (default: GitHub)
EOF
}

# The two kinds of line Cargo prints: a status verb, right-aligned in twelve
# columns and bright green on a terminal, and `error:` in bright red.
status() {
  if [[ -t 1 && -z "${NO_COLOR:-}" ]]; then
    printf '\033[1m\033[92m%12s\033[0m %s\n' "$1" "$2"
  else
    printf '%12s %s\n' "$1" "$2"
  fi
}

ok() {
  $DRY_RUN || status "$@"
}

fail() {
  if [[ -t 2 && -z "${NO_COLOR:-}" ]]; then
    printf '\033[1m\033[91m%s\033[0m: %s\n' "error" "$*" >&2
  else
    printf 'error: %s\n' "$*" >&2
  fi
  exit 1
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
    y | yes) ANSWER=true ;;
    n | no) ANSWER=false ;;
    *) fail "please answer y or n" ;;
  esac
}

can_prompt() {
  ! $ASSUME_YES && ! $DRY_RUN && { [[ -t 0 ]] || { : </dev/tty; } 2>/dev/null; }
}

# The home directory of a user. `~user` goes through the password database
# everywhere, unlike getent (missing on macOS) or dscl (macOS only).
user_home() {
  local home
  home="$(eval echo "~$1")"
  [[ "$home" != "~$1" ]] || fail "could not find the home directory of $1"
  printf '%s\n' "$home"
}

# Whether wget draws a progress bar beside its quiet output: GNU wget does
# since 1.16, with --show-progress; busybox has no such option.
wget_shows_progress() {
  wget --version 2>/dev/null | awk '
    NR == 1 {
      split($3, version, ".")
      gnu = $1 == "GNU" && $2 == "Wget"
      exit (gnu && (version[1] > 1 || (version[1] == 1 && version[2] >= 16))) ? 0 : 1
    }
    END { if (NR == 0) exit 1 }
  '
}

# Download `url` to `destination`. With `bar`, and the error output a
# terminal, curl and wget draw their progress bar; where a program reads the
# output, as tests and the extension do, they say nothing.
download_file() {
  local url="$1" destination="$2" bar="${3:-}"

  local progress=false
  if [[ -t 2 && "$bar" == "bar" ]]; then progress=true; fi
  if command -v curl >/dev/null 2>&1; then
    local options=(--fail --location --show-error --retry 3 --retry-delay 1)
    if $progress; then options+=(--progress-bar); else options+=(--silent); fi
    curl "${options[@]}" \
      --user-agent "rbm-installer" \
      --output "$destination" \
      "$url"
  elif command -v wget >/dev/null 2>&1; then
    local options=(--quiet --https-only --tries=3 --timeout=30)
    if $progress && wget_shows_progress; then options+=(--show-progress); fi
    # The bar names the file it writes: the asset, not its path in a directory
    # of this run, so wget writes the bare name from the directory.
    local directory="${destination%/*}" name="${destination##*/}"
    [[ "$directory" != "$destination" ]] || directory=.
    (
      cd -- "$directory"
      wget "${options[@]}" \
        --user-agent="rbm-installer" \
        --output-document="$name" \
        "$url"
    )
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
    # Without a release, the index answers with its list of releases.
    "${RELEASES_URL%/}") fail "no rbm release has been published at $RELEASES_URL yet" ;;
    "$RELEASES_URL/tag/"*) ;;
    *) fail "the release index returned an unexpected latest-release URI: $final_url" ;;
  esac

  printf '%s\n' "${final_url##*/}"
}

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print tolower($1)}'
  elif command -v shasum >/dev/null 2>&1; then
    # macOS
    shasum -a 256 "$1" | awk '{print tolower($1)}'
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "$1" | awk '{print tolower($NF)}'
  else
    fail "sha256sum, shasum, or openssl is required to verify the downloaded release"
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

  local tag_pattern='^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$'
  local tag asset archive checksums expected
  status Downloading "rbm for $OS/$ARCH; no release package was found next to this script"
  if [[ -n "$VERSION" ]]; then
    tag="$VERSION"
  else
    tag="$(resolve_latest_release_tag)"
  fi
  [[ "$tag" =~ $tag_pattern ]] || fail "'$tag' is not a valid rbm release tag"

  asset="rbm-$tag-$OS-$ARCH.tar.gz"
  archive="$BOOTSTRAP_DIR/$asset"
  checksums="$BOOTSTRAP_DIR/SHA256SUMS"
  download_file "$RELEASE_BASE/$tag/SHA256SUMS" "$checksums" ||
    fail "failed to download SHA256SUMS for $tag; is it a published release tag?"
  download_file "$RELEASE_BASE/$tag/$asset" "$archive" bar ||
    fail "failed to download $asset"

  expected="$(awk -v asset="$asset" '$2 == asset { print tolower($1); exit }' "$checksums")"
  [[ -n "$expected" ]] || fail "SHA256SUMS does not list $asset"
  [[ "$(sha256_of "$archive")" == "$expected" ]] ||
    fail "the downloaded archive failed SHA-256 verification"
  ok Verified "$asset"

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

# Shells may be given comma-separated and repeated: --shell zsh,fish --shell bash
add_shells() {
  local shell list="$1"
  list="${list//,/ }"
  for shell in $list; do
    case "$shell" in
      bash | zsh | fish) ;;
      *) fail "unsupported shell '$shell' (choose bash, zsh, or fish)" ;;
    esac
    [[ " $SHELLS " == *" $shell "* ]] || SHELLS="$SHELLS $shell"
  done
}

# The shells among those rbm supports that are installed here.
installed_shells() {
  local shell list=""
  for shell in $SUPPORTED_SHELLS; do
    if command -v "$shell" >/dev/null 2>&1 ||
      [[ -x "/bin/$shell" || -x "/opt/homebrew/bin/$shell" ]]; then
      list="$list $shell"
    fi
  done
  printf '%s\n' "${list# }"
}

resolve_paths() {
  if [[ "$SCOPE" == "system" ]]; then
    BIN_DIR="$SYSTEM_BIN_DIR"
  else
    if [[ -n "${SUDO_USER:-}" && "${SUDO_USER}" != "root" ]] && ((EUID == 0)); then
      TARGET_USER="$SUDO_USER"
      TARGET_HOME="$(user_home "$TARGET_USER")"
    else
      TARGET_USER=""
      TARGET_HOME="$HOME"
    fi
    BIN_DIR="$TARGET_HOME/$USER_BIN_DIR"
  fi
  BIN_PATH="$ROOT$BIN_DIR/rbm"
}

# Create a directory for the target user. Directories created on the way are
# handed to that user too; a root-owned ~/.local would block every other tool.
create_bin_directory() {
  local directory="$1" missing=() component
  component="$directory"
  while [[ ! -d "$component" ]]; do
    missing+=("$component")
    component="$(dirname -- "$component")"
  done
  mkdir -p -- "$directory"
  if [[ -n "$TARGET_USER" ]]; then
    local group
    group="$(id -gn "$TARGET_USER")"
    for component in ${missing[@]+"${missing[@]}"}; do
      chown "$TARGET_USER:$group" "$component"
    done
  fi
}

install_binary() {
  if $DRY_RUN; then
    run install -m 0755 "$SOURCE_BIN" "$BIN_PATH"
    return
  fi
  if [[ "$SCOPE" == "system" ]]; then
    privileged mkdir -p -- "$ROOT$SYSTEM_BIN_DIR"
    privileged install -m 0755 "$SOURCE_BIN" "$BIN_PATH"
  else
    create_bin_directory "$ROOT$BIN_DIR"
    if [[ -n "$TARGET_USER" ]]; then
      install -m 0755 -o "$TARGET_USER" -g "$(id -gn "$TARGET_USER")" "$SOURCE_BIN" "$BIN_PATH"
    else
      install -m 0755 "$SOURCE_BIN" "$BIN_PATH"
    fi
  fi
  ok Installed "$PACKAGE_VERSION to $BIN_PATH"
}

# rbm knows where each shell looks for completion files on this system and
# which startup files it has to adjust; it also writes as the target user.
install_completions() {
  # rbm calls the system-wide scope of its completion files `--global`.
  local arguments=(set completion install "--${SCOPE/system/global}") shell
  [[ -z "$ROOT" ]] || arguments+=(--root "$ROOT")
  $MODIFY_RC || arguments+=(--no-rc)
  for shell in $SHELLS; do
    arguments+=(--shell "$shell")
  done
  if [[ "$SCOPE" == "system" ]]; then
    privileged "$BIN_PATH" ${arguments[@]+"${arguments[@]}"}
  else
    run "$BIN_PATH" ${arguments[@]+"${arguments[@]}"}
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
    echo "  Completions:   $SUPPORTED_SHELLS"
    if $MODIFY_RC && [[ -z "$ROOT" ]]; then
      if [[ -n "$SHELLS" ]]; then
        echo "  Startup files: $SHELLS"
      else
        echo "  Startup files: the installed shells ($(installed_shells))"
      fi
    else
      echo "  Startup files: unchanged"
    fi
  else
    echo "  Completions:   skipped"
  fi
  [[ -z "$ROOT" ]] || echo "  Staged under:  $ROOT"
}

run_wizard() {
  echo "$PACKAGE_VERSION installer for $OS/$ARCH"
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
      1 | s | system) SCOPE="system" ;;
      2 | u | user) SCOPE="user" ;;
      *) fail "invalid choice '$ANSWER'" ;;
    esac
  fi
  if $INSTALL_COMPLETIONS; then
    ask_yes_no "Install shell completions for bash, zsh, and fish?"
    INSTALL_COMPLETIONS=$ANSWER
  fi
  if $INSTALL_COMPLETIONS && $MODIFY_RC && [[ -z "$ROOT" ]]; then
    ask_yes_no "Update the startup files of your shells so that rbm is on PATH and its completion is loaded?"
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
  echo "Binary:      $BIN_PATH"
  echo "Verify:      rbm --version"
  if ! $INSTALL_COMPLETIONS; then
    echo "Completions: skipped (--no-completions)"
    return
  fi
  echo "Completions: installed; open a new shell to load them."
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
    --shell)
      [[ $# -ge 2 ]] || fail "--shell needs a shell name"
      add_shells "$2"
      shift
      ;;
    --shell=*)
      add_shells "${1#--shell=}"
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
    --yes | -y)
      ASSUME_YES=true
      ;;
    --dry-run)
      DRY_RUN=true
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      fail "unknown option '$1' (use --help)"
      ;;
  esac
  shift
done

case "$(uname -s)" in
  Linux) OS="linux" ;;
  Darwin) OS="macos" ;;
  *) fail "this installer supports Linux and macOS, not $(uname -s)" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) ARCH="x64" ;;
  aarch64 | arm64) ARCH="arm64" ;;
  *) fail "no rbm release matches the $(uname -m) architecture" ;;
esac

SHELLS="${SHELLS# }"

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
  echo "Dry run: nothing was changed"
else
  status Installing "$PACKAGE_VERSION"
fi
install_binary
if $INSTALL_COMPLETIONS; then
  install_completions
fi

if $DRY_RUN; then
  exit 0
fi
print_next_steps
