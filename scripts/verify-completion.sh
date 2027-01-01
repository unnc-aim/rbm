#!/usr/bin/env bash
# Press Tab for real in bash, zsh, and fish, and check what each completes.
#
#   scripts/verify-completion.sh [label] [shell...]
#
# Run it as the user rbm was installed for, with HOME at that user's home and
# rbm reachable only through the startup files, as install.sh leaves things.
# A workspace is made in a temporary directory, each shell is then started the
# way a user opens it, a line is typed, and Enter runs it: what rbm reports
# names the service that completion gave. Needs python3, and for bash the
# bash-completion package; a shell or python3 that is missing is skipped. zsh
# completes nothing without compinit, so a home without a ~/.zshrc gets one.
set -euo pipefail

LABEL="${1:-}"
shells=("${@:2}")
(( ${#shells[@]} )) || shells=(bash zsh fish)
HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/rbm-completion.XXXXXX")"
trap 'rm -rf -- "$work"' EXIT
true_program="$(command -v true)"

fail() {
  echo "FAIL${LABEL:+ [$LABEL]}: $*" >&2
  exit 1
}

have() {
  command -v "$1" >/dev/null 2>&1
}

# A workspace that registers two below it as submodules, one of them two
# directories down, with services whose names only match loosely.
mkdir -p "$work/robot/src" "$work/nested/sim"
cat >"$work/rbm.toml" <<'EOF'
submodules = ["robot", "nested/sim"]

[[services]]
name = "base"
command = "ros2 launch robot_bringup base.launch.py"
description = "What every robot needs first"
EOF
cat >"$work/robot/rbm.toml" <<'EOF'
[[services]]
name = "ros2-demo-talker"
command = "ros2 launch demo_nodes_cpp talker.launch.xml"
description = "ROS 2 demo talker"

[[services]]
name = "ros2-demo-listener"
command = "ros2 launch demo_nodes_cpp listener.launch.xml"
description = "ROS 2 demo listener"

[[services]]
name = "ros2-soem-bringup"
command = "ros2 launch soem_bringup bringup.launch.xml"
description = "SOEM bringup"
EOF
cat >"$work/nested/sim/rbm.toml" <<'EOF'
[[services]]
name = "sim-world"
command = "ros2 launch sim_bringup world.launch.xml"
EOF

# Type KEYS in SHELL inside DIRECTORY and print what the terminal showed,
# without the escape sequences that move and color it.
press() {
  local shell="$1" keys="$2" directory="$3" escape bell
  escape="$(printf '\033')"
  bell="$(printf '\a')"
  {
    cd "$directory"
    # systemd need not run here: a stand-in for systemctl answers every query
    # with nothing, so each service is reported as missing, by name.
    # Ubuntu's /etc/zsh/zshrc runs compinit of its own, before ~/.zshrc, and
    # stops with a question where zsh's directories look insecure, as on a CI
    # image: the ~/.zshrc of the home is what is checked.
    [[ "$shell" != zsh ]] || export skip_global_compinit=1
    env -u ZDOTDIR -u XDG_DATA_HOME -u XDG_CONFIG_HOME -u BASH_ENV \
      HOME="$HOME" PATH="$PATH" TERM=xterm RBM_SYSTEMCTL="$true_program" \
      python3 "$HERE/press.py" "$shell" "$keys" || echo "press.py exited with status $?"
  } | sed -e "s/${escape}\\[[0-9;?]*[a-zA-Z]//g" -e "s/${escape}[()][A-B0-9]//g" \
    -e "s/${escape}\\][^${escape}]*${escape}\\\\//g" -e "s/${escape}\\][^${bell}]*${bell}//g" |
    tr -s ' \r' ' '
}

# Type KEYS in SHELL inside DIRECTORY, press Enter at the end, and check that
# the terminal then showed every EXPECTED string.
shows() {
  local shell="$1" keys="$2" directory="$3" expected output
  output="$(press "$shell" "$keys<enter>" "$directory" | tr '\n' ' ')"
  shift 3
  for expected in "$@"; do
    [[ "$output" == *"$expected"* ]] ||
      fail "$shell: typing '$keys' did not show '$expected' (got:$output)"
  done
  echo "ok${LABEL:+ [$LABEL]}: $shell: '$keys' shows $*"
}

have python3 || {
  echo "skipped${LABEL:+ [$LABEL]}: python3 is not installed"
  exit 0
}

for shell in "${shells[@]}"; do
  have "$shell" || {
    echo "skipped${LABEL:+ [$LABEL]}: $shell is not installed"
    continue
  }
  case "$shell" in
    bash)
      # bash comes up as a login shell, which is where a distribution loads
      # bash-completion; Homebrew keeps its copy under another prefix.
      candidate=''
      [[ -n "${BASH_COMPLETION:-}" ]] || for candidate in \
        /usr/share/bash-completion/bash_completion /etc/bash_completion \
        /etc/profile.d/bash_completion.sh /opt/homebrew/etc/profile.d/bash_completion.sh; do
        [[ -r "$candidate" ]] && break
      done
      [[ -n "${BASH_COMPLETION:-}" || -r "$candidate" ]] || {
        echo "skipped${LABEL:+ [$LABEL]}: bash-completion is not installed"
        continue
      }
      ;;
    zsh)
      [[ -e "$HOME/.zshrc" ]] || echo 'autoload -Uz compinit && compinit -u' >"$HOME/.zshrc"
      ;;
  esac

  # A command by its beginning; a service by a word inside its name and by
  # scattered letters, in the workspace it is declared in and in the one above
  # it that registers this one; and the services of the workspace a directory
  # is in, from a directory below it.
  shows "$shell" 'rbm stat<tab>' "$work" '<base.service>' 'Services: 5,'
  shows "$shell" 'rbm status bri<tab>' "$work" '<ros2-soem-bringup.service>' 'Services: 1,'
  shows "$shell" 'rbm status dlt<tab>' "$work/robot" '<ros2-demo-listener.service>' 'Services: 1,'
  shows "$shell" 'rbm status sim<tab>' "$work/robot/src" '<sim-world.service>' 'Services: 1,'
  shows "$shell" 'rbm status bas<tab>' "$work/nested/sim" '<base.service>' 'Services: 1,'
  shows "$shell" 'rbm lis<tab>' "$work/robot" 'base.service' 'sim-world.service'

  # A command by its short form, which is a word of its own.
  shows "$shell" 'rbm ls<tab>' "$work/robot" 'base.service' 'sim-world.service'

  # An option by its beginning, where the command takes it. What the line
  # does once completed says more than its echo, which fish 3.3 redraws in
  # two pieces now and then. The stand-in for systemctl lets a dry run
  # through for whoever runs it.
  output="$(press "$shell" 'rbm status --mach<tab><enter>' "$work" | tr '\n' ' ')"
  [[ "$output" == *"No services found"* || "$output" == *"Services:"* ]] ||
    fail "$shell: 'rbm status --mach<tab>' did not run 'rbm status --machine' (got:$output)"
  echo "ok${LABEL:+ [$LABEL]}: $shell: 'rbm status --mach<tab>' shows every unit on the machine"
  shows "$shell" 'rbm start --dr<tab>' "$work" 'Planned'

  # A directory, then the config file inside it, through --config: that file
  # alone, whatever registers it.
  shows "$shell" 'rbm -c ro<tab>rbm<tab> list' "$work" 'ros2-demo-talker' 'ros2-soem-bringup'

  # With several candidates left, fish shows its pager at once, zsh lists on
  # the second Tab, and bash on the third, after the common prefix. The line
  # is never run: the listing is the point.
  case "$shell" in
    bash) listing='<tab><tab><tab>' ;;
    zsh) listing='<tab><tab>' ;;
    fish) listing='<tab>' ;;
  esac
  output="$(press "$shell" "rbm status $listing" "$work/robot" | tr '\n' ' ')"
  offered=(ros2-demo-talker ros2-demo-listener ros2-soem-bringup sim-world)
  # bash cannot show the descriptions that zsh and fish do.
  [[ "$shell" == bash ]] || offered+=('ROS 2 demo talker' 'SOEM bringup')
  for item in "${offered[@]}"; do
    [[ "$output" == *"$item"* ]] ||
      fail "$shell: 'rbm status $listing' did not show '$item' (got:$output)"
  done
  echo "ok${LABEL:+ [$LABEL]}: $shell: 'rbm status $listing' offers ${offered[*]}"

  # The values of an option that takes one, where more options used to be
  # offered. The line is never run: `rbm set ros2` writes the startup files.
  output="$(press "$shell" "rbm set ros2 --rmw $listing" "$work" | tr '\n' ' ')"
  for item in cyclonedds fastrtps; do
    [[ "$output" == *"$item"* ]] ||
      fail "$shell: 'rbm set ros2 --rmw $listing' did not show '$item' (got:$output)"
  done
  [[ "$output" != *--localhost-only* ]] ||
    fail "$shell: 'rbm set ros2 --rmw $listing' offered an option (got:$output)"
  echo "ok${LABEL:+ [$LABEL]}: $shell: 'rbm set ros2 --rmw $listing' offers what --rmw takes, and no option"

  # What a workspace registers, by the command that shows it; and what
  # `remove` takes, with its dry run, which changes nothing.
  shows "$shell" 'rbm submodule stat<tab>' "$work" 'robot (' 'nested/sim (sim-world)'
  shows "$shell" 'rbm submodule remove --dr<tab> ro<tab>' "$work" 'Planned unregister robot from'

  # The subcommands of `rbm submodule`, and for `add` the directories below the
  # workspace. The lines are never run.
  output="$(press "$shell" "rbm submodule $listing" "$work" | tr '\n' ' ')"
  for item in status add remove; do
    [[ "$output" == *"$item"* ]] ||
      fail "$shell: 'rbm submodule $listing' did not show '$item' (got:$output)"
  done
  echo "ok${LABEL:+ [$LABEL]}: $shell: 'rbm submodule $listing' offers status, add and remove"
  output="$(press "$shell" "rbm submodule add $listing" "$work" | tr '\n' ' ')"
  for item in robot/src nested/sim; do
    [[ "$output" == *"$item"* ]] ||
      fail "$shell: 'rbm submodule add $listing' did not show '$item' (got:$output)"
  done
  echo "ok${LABEL:+ [$LABEL]}: $shell: 'rbm submodule add $listing' offers the directories below"

  # A value joined to its option by `=`, which bash hands over in pieces.
  shows "$shell" 'rbm --color=nev<tab>help' "$work" 'Boot Manager for ROS projects'

  # A subcommand of a subcommand by its beginning, run without one of its own.
  shows "$shell" 'rbm set com<tab>' "$work" 'rbm set completion' 'Usage: rbm set completion'

  # Where two subcommands begin the same, `completion` and `colcon`, both are offered; the line is never run.
  output="$(press "$shell" "rbm set co$listing" "$work" | tr '\n' ' ')"
  for item in completion colcon; do
    [[ "$output" == *"$item"* ]] ||
      fail "$shell: 'rbm set co$listing' did not show '$item' (got:$output)"
  done
  echo "ok${LABEL:+ [$LABEL]}: $shell: 'rbm set co$listing' offers completion and colcon"
done

echo "ALL COMPLETION CHECKS PASSED${LABEL:+ for $LABEL}"
