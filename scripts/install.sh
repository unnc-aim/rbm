#!/usr/bin/env bash
# Install an extracted rbm release, or bootstrap it from GitHub Releases.
#
# Runs on Linux distributions and on macOS with only the stock tools: Apple's
# bash 3.2 and the BSD userland. Everything shell-specific (completion files,
# startup-file hooks) is done by `rbm set completion install`, so this script only
# has to download, verify, place the binary, and ask whether to go on.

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
DOCUMENTATION="https://github.com/$REPOSITORY#readme"

OS=""
ARCH=""
SCOPE=""
# Set when the plan was for all users and no password came for sudo, and the
# current user was agreed to instead.
SCOPE_FALLBACK=false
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
# The same in two words, `rbm 0.1.2`.
PACKAGE_ID="rbm"
BIN_DIR=""
BIN_PATH=""
# What is at the binary's place already, as `installed_version` finds it.
INSTALLED=""
# The rbm of the other scope, as `other_scope_version` finds it, where it is,
# and whom it is installed for.
OTHER=""
OTHER_PATH=""
OTHER_WHERE=""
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

Installs rbm together with the shell completions that make `rbm <Tab>`
work: for all users under /usr/local, the default, or with --user, without
root, for the current user under ~/.local. The plan is shown and asked about
once, before anything is written; for all users, where sudo needs a password,
it is asked for after that. Without a local release package next to this
script, the latest GitHub release is downloaded and verified first. Works on
Linux and macOS.

Options:
  --system            Install for all users under /usr/local
  --user              Install for the current user under ~/.local
  --no-completions    Do not install shell completion files
  --no-rc             Leave the shell startup files alone (--no-modify-rc)
  --shell SHELL       Configure only this shell: bash, zsh, or fish.
                      May be repeated; defaults to the installed shells
  --version TAG       Install a specific release tag (default: latest)
  --root DIR          Stage everything under DIR instead of the real root
  --yes               Install without asking
  --dry-run           Print the planned steps without changing anything
  -h, --help          Show this help

Without --user, rbm is installed for all users: through sudo where the
script does not run as root. Where no password is given for sudo, or a wrong
one three times, the installer asks whether to install for the current user
instead; with --yes it ends and says how to go on.

Environment:
  RBM_RELEASES_URL    Release index to download from (default: GitHub); set it
                      where GitHub is out of reach, to an index that mirrors
                      the releases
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

# End with `error: message`; a second argument is the line of help after it,
# as rbm prints it: plain, after a blank line.
fail() {
  if [[ -t 2 && -z "${NO_COLOR:-}" ]]; then
    printf '\033[1m\033[91m%s\033[0m: %s\n' "error" "$1" >&2
  else
    printf 'error: %s\n' "$1" >&2
  fi
  if (($# > 1)); then
    printf '\nhelp: %s\n' "$2" >&2
  fi
  exit 1
}

# What to do where the index cannot be reached: an index that mirrors the
# releases, named in RBM_RELEASES_URL. The domain is one that stands for any.
mirror_help() {
  printf 'set RBM_RELEASES_URL to an index that mirrors the releases, for example: RBM_RELEASES_URL=https://mirrors.example.org/rbm'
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
    )" || fail "failed to resolve the latest rbm release from $RELEASES_URL/latest" "$(mirror_help)"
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
      fail "failed to resolve the latest rbm release from $RELEASES_URL/latest" "$(mirror_help)"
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
    fail "failed to download SHA256SUMS for $tag from $RELEASE_BASE/$tag/SHA256SUMS; is it a published release tag?" "$(mirror_help)"
  download_file "$RELEASE_BASE/$tag/$asset" "$archive" bar ||
    fail "failed to download $asset from $RELEASE_BASE/$tag/$asset" "$(mirror_help)"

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

# Whether a system-wide install may write: the script runs as root, or
# everything goes under a directory (--root), or sudo has the password. Where
# sudo needs none for what it runs, nothing is asked: `sudo -v` would ask for
# one anyway where a rule that wants a password stands before the one that
# does not. Else sudo asks here, three times at most, as sudo does. False
# where none was given, or sudo is not on this machine.
has_root() {
  ((EUID == 0)) && return 0
  [[ -n "$ROOT" ]] && return 0
  command -v sudo >/dev/null 2>&1 || return 1
  sudo -n true 2>/dev/null && return 0
  sudo -v
}

# The scope where none was named: for all users, which is what an install is.
# --user alone takes the current user's directories from the start.
default_scope() {
  if [[ -n "$SCOPE" ]]; then
    return
  fi
  SCOPE="system"
}

# Root for the plan that was agreed to, or the current user instead. Where no
# password comes for sudo, the installer asks whether to install for the
# current user; that plan is shown then, and nothing is asked again. With
# --yes nothing can be asked, so the install ends with how to go on. A dry
# run needs no root.
root_or_user() {
  $DRY_RUN && return 0
  [[ "$SCOPE" == "system" ]] || return 0
  has_root && return 0
  can_prompt ||
    fail "no password came for sudo, and rbm is installed for all users without --user" "run the installer as root, or with --user to install for the current user"
  echo
  ask_yes_no "No password for sudo: install for the current user under ~/$USER_BIN_DIR instead?"
  if ! $ANSWER; then
    echo "Aborted: nothing was changed."
    exit 0
  fi
  SCOPE="user"
  SCOPE_FALLBACK=true
  resolve_paths
  installed_version
  other_scope_version
  echo
  print_plan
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

# What `rbm --version` says in its first two words, `rbm 0.1.2`; the build
# stamp that follows is dropped. Nothing where it does not say that.
short_version() {
  local version="$1"
  # shellcheck disable=SC2086 # the words of the version are what is counted
  set -- $version
  [[ "${1:-}" == "rbm" && "${2:-}" =~ ^[0-9] ]] || return 0
  printf '%s %s\n' "$1" "$2"
}

# What is at the binary's place already: `rbm 0.1.1` as the rbm there says of
# itself, `a file` where something is there that does not answer as rbm does,
# and nothing where the place is free.
installed_version() {
  INSTALLED=""
  [[ -e "$BIN_PATH" ]] || return 0
  INSTALLED="a file"
  [[ -x "$BIN_PATH" ]] || return 0
  INSTALLED="$(short_version "$("$BIN_PATH" --version 2>/dev/null || true)")"
  [[ -n "$INSTALLED" ]] || INSTALLED="a file"
}

# The rbm of the other scope, where there is one: a system-wide one is on
# every user's PATH already, and a user's own shadows it, so the plan says so.
other_scope_version() {
  OTHER=""
  OTHER_PATH=""
  [[ -z "$ROOT" ]] || return 0
  local user="${SUDO_USER:-}"
  if [[ "$SCOPE" == "system" ]]; then
    if [[ -n "$user" && "$user" != "root" ]] && ((EUID == 0)); then
      OTHER_PATH="$(user_home "$user")/$USER_BIN_DIR/rbm"
    else
      OTHER_PATH="$HOME/$USER_BIN_DIR/rbm"
    fi
    OTHER_WHERE="for the current user"
  else
    OTHER_PATH="$SYSTEM_BIN_DIR/rbm"
    OTHER_WHERE="for all users"
  fi
  [[ -x "$OTHER_PATH" ]] || return 0
  OTHER="$(short_version "$("$OTHER_PATH" --version 2>/dev/null || true)")"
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

# The plan: what is installed where, so that one answer settles it.
print_plan() {
  local completions="$SUPPORTED_SHELLS"
  [[ -z "$SHELLS" ]] || completions="$SHELLS"
  echo "Plan:"
  local who="the current user" where
  if [[ "$SCOPE" == "system" ]]; then
    who="all users"
  elif [[ -n "$TARGET_USER" ]]; then
    who="$TARGET_USER"
  fi
  where="in $BIN_DIR"
  if [[ "$SCOPE" == "system" && $EUID != 0 && -z "$ROOT" ]]; then
    where="$where, through sudo"
  elif $SCOPE_FALLBACK; then
    where="$where, since no password was given for sudo"
  fi
  echo "  Install:       $PACKAGE_ID for $who, $where"
  if [[ -n "$INSTALLED" ]]; then
    if [[ "$INSTALLED" == "$PACKAGE_ID" ]]; then
      echo "  In place:      $INSTALLED at $BIN_PATH already; it is written again"
    elif [[ "$INSTALLED" == "a file" ]]; then
      echo "  Replaces:      the file at $BIN_PATH"
    else
      echo "  Replaces:      $INSTALLED at $BIN_PATH"
    fi
  fi
  if [[ -n "$OTHER" ]]; then
    echo "  In place too:   $OTHER $OTHER_WHERE, at $OTHER_PATH; it is left as it is"
  fi
  if $INSTALL_COMPLETIONS; then
    local line="  Completions:   for $completions"
    if $MODIFY_RC && [[ -z "$ROOT" ]]; then
      echo "$line, with their startup-file hooks"
    elif [[ -n "$ROOT" ]]; then
      echo "$line; the startup files are left alone (staged)"
    else
      echo "$line; the startup files are left alone (--no-rc)"
    fi
  else
    echo "  Completions:   none (--no-completions)"
  fi
  [[ -z "$ROOT" ]] || echo "  Staged under:  $ROOT"
}

run_wizard() {
  echo "$PACKAGE_VERSION installer for $OS/$ARCH"
  echo
  print_plan
  if can_prompt; then
    echo
    ask_yes_no "Proceed?"
    if ! $ANSWER; then
      echo "Aborted: nothing was changed."
      exit 0
    fi
  fi
}

# What to do with rbm now that it is there for the first time.
print_next_steps() {
  echo
  echo "Next steps:"
  echo "  rbm init --demo    in an empty directory: a talker and a listener, to see rbm work; then: rbm apply"
  echo "  rbm init           in a ROS workspace instead"
  echo "Documentation: $DOCUMENTATION"
  # A new shell puts the directory on PATH where the startup files were
  # changed; left alone, the shell has to be told by the user.
  if { ! $INSTALL_COMPLETIONS || ! $MODIFY_RC; } && [[ "$SCOPE" == "user" ]]; then
    case ":$PATH:" in
      *":$BIN_DIR:"*) ;;
      *) echo "note: $BIN_DIR is not on PATH; add it to the startup file of your shell" ;;
    esac
  fi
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
    --no-modify-rc | --no-rc)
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
PACKAGE_ID="$(short_version "$PACKAGE_VERSION")"
[[ -n "$PACKAGE_ID" ]] || PACKAGE_ID="$PACKAGE_VERSION"

# Two copies on PATH would shadow each other; packages own their own files.
if command -v rbm >/dev/null 2>&1 && command -v dpkg-query >/dev/null 2>&1; then
  if dpkg-query -S "$(command -v rbm)" >/dev/null 2>&1; then
    echo "note: rbm at $(command -v rbm) is owned by a dpkg package; remove that package to avoid two copies."
  fi
fi

default_scope
resolve_paths
installed_version
other_scope_version
run_wizard
root_or_user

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
# Where rbm was installed already, its user knows what to do with it.
[[ -n "$INSTALLED" ]] || print_next_steps
