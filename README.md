# rbm

[![CI](https://github.com/unnc-aim/rbm/actions/workflows/ci.yml/badge.svg)](https://github.com/unnc-aim/rbm/actions/workflows/ci.yml) [![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue)](./LICENSE)

Boot Manager for ROS projects.

`rbm` turns what a ROS workspace declares in one `rbm.toml` into services of the machine, systemd units on Linux and launchd daemons on macOS. They start on boot and come back after a failure, each after the ones it needs; `apply` brings the service manager in line with the file and removes only what the file owned. A single binary writes them and ships its own dynamic shell completion: on every Tab the installed script asks `rbm` for the candidates, so services, commands and options complete without regenerating any file.

---

## Highlights

- **One file, many services** — a `[[services]]` table each, with dependencies and a user of its own, and under systemd settings for the `[Service]` section, all declarative.
- **Easy to use** — `init` writes the file filled in from the machine, `add` fills it in from the packages of the workspace, `build` builds the package a service runs, `apply` deploys it, and `set` aligns the DDS environment of the shells with the services and sets the defaults of `colcon build`.
- **Reconcile, don't replace** — `apply` restarts a service whose unit file changed, takes down what the file no longer has and leaves the rest running; a unit edited by hand is shown as a diff before it is replaced.
- **Multi-project friendly** — one `rbm.toml` per workspace, and `submodules` let one command cover a workspace and those below it.
- **Safe by default** — a checksum in every unit, `--dry-run` on the commands that deploy, and as root only a file of root, or of the user who asked for root, is run.
- **Zero magic** — ordinary systemd unit files and launchd plists, which `systemctl status` and `launchctl print` explain like any other service.

## Table of contents

- [Highlights](#highlights)
- [Table of contents](#table-of-contents)
- [Quick start](#quick-start)
- [Installation](#installation)
- [CLI](#cli)
   - [Action reference](#action-reference)
   - [Exit codes](#exit-codes)
   - [Shell completion](#shell-completion)
   - [Scoping: the nearest `rbm.toml`](#scoping-the-nearest-rbmtoml)
   - [Submodules](#submodules)
- [Adding services interactively (`rbm add`)](#adding-services-interactively-rbm-add)
- [Building (`rbm build`)](#building-rbm-build)
- [Setting up the shell (`rbm set`)](#setting-up-the-shell-rbm-set)
- [ROS DDS environment (`rbm set ros2`)](#ros-dds-environment-rbm-set-ros2)
- [Logs (`rbm logs`)](#logs-rbm-logs)
- [Health check (`rbm doctor`)](#health-check-rbm-doctor)
- [Init](#init)
- [TOML reference](#toml-reference)
- [File tracking and safety](#file-tracking-and-safety)
- [FAQ](#faq)
- [Development](#development)
- [Contributing](#contributing)
- [Acknowledgements](#acknowledgements)

## Quick start

```bash
# 1. install
curl -fsSL https://raw.githubusercontent.com/unnc-aim/rbm/main/scripts/install.sh | bash
rbm --version          # sanity check

# 2. see it run: the two demo nodes of ROS 2, talker and listener, in any empty directory
mkdir ~/demo && cd ~/demo
rbm init --demo
rbm apply              # write the unit files, start the two, enable them on boot
rbm status             # how is everything doing?
rbm logs               # follow the logs, until Ctrl+C

# 3. in your ROS workspace, write rbm.toml, filled in from this machine
cd ~/robot_ws
rbm init

# 4. build the workspace: rbm add offers what is installed
rbm build

# 5. add services: it asks which packages to run, and how. Or write [[services]] tables by hand
rbm add

# 6. deploy, and live happily ever after
rbm apply
rbm build demo-talker # changed a package? build the one a service runs
```

<img src="docs/screenshots/status.png" width="1702" alt="rbm status lists the six services of the example configuration: three active, with how long each has been up; one failed, with how its last run ended and where its logs are; one that starts only when named; and one that is not installed yet, with what to run">

That's it. The services now survive reboots and restart themselves on failure.

## Installation

> **Note:** The Linux binaries are static, so no particular glibc version is required. On macOS the services run under launchd.

### Install script

```bash
curl -fsSL https://raw.githubusercontent.com/unnc-aim/rbm/main/scripts/install.sh | bash
```

The installer shows its plan and asks once. rbm is installed for all users under `/usr/local`, through sudo where the script does not run as root: where sudo needs a password, it is asked for once the plan was agreed to, and where none is given, or a wrong one three times, the installer asks whether to install for the current user under `~/.local` instead. `--user` installs there from the start, without root. It downloads the latest release for the current platform, with a progress bar on a terminal, verifies it against `SHA256SUMS`, installs the binary together with its shell completions and the startup-file hooks they need, and is safe to rerun: where rbm is installed already, the plan says which version replaces which. The same command works on Linux, on macOS with Apple Silicon, and on macOS with Intel.

| Option             | Effect                                                 |
| ------------------ | ------------------------------------------------------ |
| `--system`         | Install for all users under `/usr/local`               |
| `--user`           | Install for the current user under `~/.local`          |
| `--no-completions` | Skip the shell completion files                        |
| `--no-rc`          | Leave the shell startup files alone (`--no-modify-rc`) |
| `--shell SHELL`    | Configure only this shell: `bash`, `zsh`, or `fish`    |
| `--version TAG`    | Install a specific release, for example `v0.1.0`       |
| `--root DIR`       | Stage everything under `DIR` instead of the real root  |
| `--yes`            | Install without asking                                 |
| `--dry-run`        | Print the planned steps without changing anything      |

`--shell` may be repeated; by default every installed shell is configured. With `--yes` nothing is asked: where sudo has no password, the installer ends and names `--user`. `RBM_RELEASES_URL` names the index of releases the installer downloads from, GitHub by default: where GitHub is out of reach, set it to an index that mirrors the releases, as in `RBM_RELEASES_URL=https://mirrors.example.org/rbm`.

On macOS the script runs with the bash 3.2 that ships with the system, and it installs for zsh, the default login shell, without any extra setup.

### Distribution packages

Every release carries `.deb`, `.rpm`, `.apk` and Arch Linux packages for `x86_64` and `aarch64`. They install `rbm` to `/usr/bin` with the completion files at the conventional paths of that distribution, and each is named as the tarball of its platform is: `rbm-v<version>-linux-x64.deb`.

```bash
sudo apt install ./rbm-v0.1.0-linux-x64.deb
```

The same packages are in an apt repository and a dnf one, at `https://unnc-aim.github.io/rbm/` and signed with one key, so the package manager checks every package and `apt upgrade` and `dnf upgrade` bring the next release. The key is imported once, from the same address:

```bash
curl -fsSL https://unnc-aim.github.io/rbm/gpg/rbm.asc | sudo gpg --dearmor -o /usr/share/keyrings/rbm.gpg --yes
echo "deb [signed-by=/usr/share/keyrings/rbm.gpg] https://unnc-aim.github.io/rbm/apt stable main" | sudo tee /etc/apt/sources.list.d/rbm.list
sudo apt update && sudo apt install rbm
```

```bash
sudo curl -fsSL https://unnc-aim.github.io/rbm/gpg/rbm.asc -o /tmp/rbm.asc && sudo rpm --import /tmp/rbm.asc
sudo tee /etc/yum.repos.d/rbm.repo >/dev/null <<'EOF'
[rbm]
name=rbm
baseurl=https://unnc-aim.github.io/rbm/rpm/$basearch
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=https://unnc-aim.github.io/rbm/gpg/rbm.asc
EOF
sudo dnf install rbm.$(arch)
```

`rbm.$(arch)` names the package of this machine's architecture, `x86_64` or `aarch64`: Fedora has a package called `rbm` of its own, and this tells the two apart.

With Homebrew, on macOS and on Linux:

```bash
brew install unnc-aim/rbm/rbm
rbm set completion install
```

`rbm set completion install` puts the completion files where the shells of this user look, which the package leaves to `rbm` itself; `brew upgrade` brings the next release.

On Arch Linux the package is in the AUR, built from the release's own Arch package:

```bash
paru -S rbm
```

`paru` stands for the AUR helper of your choice; `pacman -U rbm-v<version>-linux-x64.pkg.tar.zst` installs the same package from a release by hand.

### Upgrade

An install made by `install.sh` is brought to the latest release by `rbm upgrade`. It finds where the rbm that runs was installed, `/usr/local` or `~/.local`, downloads the release for the platform, verifies it against `SHA256SUMS` and replaces the binary; the completion files ask `rbm` itself for what to offer, so they are left as they are. For all users the password is asked for, as by the other commands. With the latest one in place already nothing is downloaded and no password is asked for, and `--dry-run` says what would happen.

```bash
rbm upgrade              # the latest release
rbm upgrade --beta       # the latest beta
rbm upgrade --release    # the latest release again, whatever runs
```

`--beta` takes the latest pre-release of the index, the `v0.1.0-beta.12` that the Beta workflow publishes, whatever runs; `--release` takes the latest release also where a plain upgrade would say that a newer rbm runs. `--releases URL` names another index, as `RBM_RELEASES_URL` does for the installer: the latest release is where its `latest` leads, and the latest beta is the first pre-release of its `releases.atom` feed. Packages are upgraded by the package manager.

### Compatibility

| System                                      | `x86_64`  | `aarch64`  | How it is checked                                                                                   |
| ------------------------------------------- | --------- | ---------- | --------------------------------------------------------------------------------------------------- |
| Ubuntu 22.04, Ubuntu 24.04, Debian 12       | Yes       | Yes        | Package and installer checked in a container by hand, `scripts/verify-in-docker.sh`                 |
| Fedora 41, Rocky Linux 9, openSUSE Leap 15  | Yes       | Yes        | Package and installer checked in a container by hand, `scripts/verify-in-docker.sh`                 |
| Arch Linux, Alpine 3.21                     | Yes       | Yes        | Package and installer checked in a container by hand, `scripts/verify-in-docker.sh`                 |
| macOS 11 and later                          | Yes       | Yes        | Cross-built on Linux, Mach-O header checked per release; services with a stand-in for `launchctl`   |
| WSL 2                                       | Yes       | Yes        | The same binary as Linux: systemd turned on by `rbm set wsl`; not run on a real WSL                 |

The Linux binaries are static, so no particular glibc version is required. The services need systemd as the first process: under WSL turn it on with `rbm set wsl`, and in a container start the container with systemd as PID 1; where it does not run, `rbm` says so and writes nothing. On macOS the services run under launchd, with the same commands: see [Can the services run on macOS?](#can-the-services-run-on-macos), and [Under WSL?](#under-wsl).

| ROS                   | Status                                                                                                                                                                                                                    |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| ROS 2 Jazzy           | On a real machine: every command. In a container: `init`, and `add` for a launch file and an executable                                                                                                                   |
| Other ROS 2 releases  | Same layout, expected to work; the `--show-args` output of Humble is covered by tests                                                                                                                                     |
| ROS 1 Noetic          | On a real machine (Ubuntu 20.04): `init`, `add`, and the services as units. A `roslaunch` service starts its own master when `roscore` is not up yet, so start `roscore` first and the rest after it; `set` is ROS 2 only |

| Shell | Completion is loaded by                              | Needs the framework                               |
| ----- | ---------------------------------------------------- | ------------------------------------------------- |
| bash  | bash-completion, on the next Tab                     | `bash-completion` (Homebrew: `bash-completion@2`) |
| zsh   | `$fpath`, in a new session                           | none; it is the macOS default shell               |
| fish  | the completion directory, in a new session           | none                                              |

`rbm` asks the installed zsh and fish where they look for completion files, so shells installed by Homebrew or MacPorts work as well as the system ones.

### Uninstall

An install made by `install.sh` is removed by the `uninstall.sh` shipped in the same release archive, and upgraded by `rbm upgrade`. Packages are removed by the package manager.

```bash
./uninstall.sh            # detects the scope of the existing install
sudo apt remove rbm
```

## CLI

```text
rbm [OPTIONS] <COMMAND>
```

Commands that change what the service manager runs need root, and ask for the password themselves when typed in a terminal: `rbm apply` is enough, `sudo` in front is not needed. From a script, where nobody could answer, such a command stops and says to rerun it with `sudo`, unless `SUDO_ASKPASS` names a program to ask with. A `--dry-run` changes nothing and needs no root, and neither does a command that finds its work done: `prune` with nothing to prune, `install` with every unit file in place already, `apply` with every service as its file wants it, `uninstall` with nothing installed, or `start` with its kind when every service is as asked already. `logs` and `status --long` ask the same way on systemd where this user may not read the journal of the machine, `rbm upgrade` for an install under `/usr/local`, and `rbm set wsl` for `/etc/wsl.conf`. The other commands run as anyone.

| Command                                      | Short form  | What it does                                                                                                                     |
| -------------------------------------------- | ----------- | -------------------------------------------------------------------------------------------------------------------------------- |
| `rbm init`                                   |             | Writes `rbm.toml` for a workspace; `--demo`, the two demo nodes of ROS 2                                                         |
| `rbm add [TARGET]`                           |             | Adds services from the packages of the workspace; offers to build it first                                                       |
| `rbm build [SERVICE…] [-- …]`                |             | Runs `colcon build` for the packages the services run, where they run                                                            |
| `rbm install [SERVICE…]`                     | `i`         | Writes the unit files of the services named, or of the workspace; nothing is started                                             |
| `rbm apply [SERVICE…]`                       |             | Writes the unit files; starts, enables and waits for each to stay up; restarts those whose file changed, removes what is gone    |
| `rbm start [SERVICE…]`                       |             | Starts services                                                                                                                  |
| `rbm stop [SERVICE…]`                        |             | Stops services                                                                                                                   |
| `rbm restart [SERVICE…]`                     |             | Restarts services                                                                                                                |
| `rbm enable [SERVICE…]`                      |             | Enables services on boot                                                                                                         |
| `rbm disable [SERVICE…]`                     |             | Disables services on boot                                                                                                        |
| `rbm uninstall [SERVICE…]`                   |             | Stops, disables and removes the services named, or of the workspace                                                              |
| `rbm prune`                                  |             | Removes the units whose `rbm.toml` is gone                                                                                       |
| `rbm status [SERVICE…]`                      | `st`        | Shows what the services are doing and for how long; `--check` exits with 1 where `rbm apply` would change something              |
| `rbm logs [SERVICE…]`                        | `log`       | The logs of the services: a viewer on a terminal, plain lines otherwise                                                          |
| `rbm list`                                   | `ls`        | Prints the unit names, one per line                                                                                              |
| `rbm doctor`                                 |             | Checks the machine and the workspace, and says what to do about what is wrong                                                    |
| `rbm submodule …`                            |             | Shows the registered directories, registers and removes them                                                                     |
| `rbm set ros2 … \| completion … \| …`        |             | The DDS variables, the defaults of colcon, the completion and systemd on in WSL; on a panel, or what rbm recommends              |
| `rbm upgrade`                                |             | Replaces rbm with the latest release, where it was installed                                                                     |

A short form is the same command under a shorter spelling: `rbm ls` is `rbm list`. It takes the same options, and it completes on its own.

A service is named by its unit or without the suffix: `foxglove-bridge` is `foxglove-bridge.service`. Without names, a command takes a group of the workspace:

- `start` and `enable` take every service that is not `start = "manual"`.
- `stop` and `disable` take every service that is not `stop = "manual"`.
- `restart` takes both.
- `--all` includes the ones left out.

`install`, `apply` and `uninstall` take the services named as well, as many as needed, to put one in place, bring it up or take it down on its own: `rbm install driver` writes that unit file alone, and `rbm apply driver` starts it, though `start = "manual"`. Named, a service is started and taken down whatever `start` and `stop` say, and `uninstall` asks nothing about the submodules.

`--dry-run` lists what would be done without changing anything, and needs no root; `--force` takes yes for every question. A question on a terminal is answered with the arrow keys, or by typing, and cancelled with Esc or Ctrl+C: with it the command, and nothing is done. Each help page lists only what its command takes:

| Option                      | Commands                                                                                    | What it does                                                                           |
| --------------------------- | ------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| `-c`, `--user`, `--global`  | Every command but `set` and `upgrade`                                                       | Which `rbm.toml` is worked on                                                          |
| `-a`, `--all`               | `install`, `apply`, `uninstall`, and `start` with its kind                                  | Include the services kept out of the group by `start = "manual"` or `stop = "manual"`  |
| `-f`, `--force`             | `init`, `install`, `apply`, `uninstall`, `prune`, `set`, `submodule add` and `remove`       | Take yes for every question, in `rbm set` what rbm recommends                          |
| `-d`, `--dry-run`           | The same, `start` with its kind, `build`, `set` with `ros2`, `build`, `wsl`, and `upgrade`  | List what would be done without changing anything                                      |
| `--color`, `-v`, `-q`       | Every command                                                                               | As in Cargo: coloring, diagnostic details, no status lines                             |

`start` and its kind ask nothing, so they take no `--force`, and `submodule status` only looks. What is left is each command's own: `--minimal` and `--demo` for `init`, `-l`, `--machine`, `--json`, `--watch` and `--check` for `status`, `--wait` for `apply`, `-r` and `--lines N` for `logs`, `--machine` for `list`, and `--all-packages`, `--external` (`-e`) and `--apply` (`-a`) for `add`; a tool stands in for the person at the terminal with `--list`, and with the answers on the command line, `--launch`, `--run`, `--argument`, `--param`, `--params-file`, `--name`, `--description`, `--replace` and `-y`. `rbm submodule` takes the file options before or after its subcommand, and `submodule status` takes `--json`.

**Actions:** `init` · `install` · `apply` · `uninstall` · `start` · `stop` · `restart` · `enable` · `disable` · `status` · `logs` · `list` · `prune` · `add` · `build` · `submodule` · `set` · `upgrade` · `doctor`

### Action reference

- **`init`** — Scaffolds a default `rbm.toml` in the current directory: notes on what a service can say and on the commands, a commented example of each kind of service, and `[default]` filled in with the ROS installation under `/opt/ros` and the `ROS_DOMAIN_ID` of the shell. The file names no account and no shell: the services run as whoever deploys them. Use `--force` to write it again, `--config FILE` to write elsewhere, `--minimal` for a short file without the notes, or `--demo` for a file that runs the two demo nodes of ROS 2, talker and listener. See [Init](#init).
- **`install`** — Writes the unit files of the services named, or of the workspace, and reloads systemd; nothing is started, so that the files can be inspected with `systemctl cat` first. A service with a source script missing is skipped with a warning, and the others are still installed. A unit file in place as `rbm.toml` describes it is left as it is and said to be unchanged; with every one in place already, no password is asked for. Under launchd a plist in place comes up at the next boot by itself, so it is kept from it until `rbm apply`. **Requires root.**
- **`apply`** — Brings the machine in line with `rbm.toml`: the unit files are written, the services started and enabled on boot, and a service that runs a unit file written again is restarted. A service with `start = "manual"` is installed but not started, unless it is named; one with `enable = false` is started but not enabled. A service that is active, and enabled, as its file wants already is left alone, and counted as running already. Without a service named, what the file no longer defines is taken down first; only the units this file owns are touched. What was started or restarted is then waited for, two seconds by default as `confirm_sec` of `[apply]` says, and asked once whether it stayed up: a service that did not is said with how it ended, `rbm apply` exits with 101, and the help names `rbm logs` for it; `--wait SEC` sets the wait for one run, and a dry run waits for nothing. To restart everything after a build, use `restart`. **Requires root.**
- **`uninstall`** — Stops, disables and removes the services named, or of the workspace. From the workspace that registers submodules, their services are asked about first, unless the services are named; from inside one, it is the only one on the line. A service with `stop = "manual"` is kept unless `--all` is given or it is named. A service with neither a unit file in place nor anything systemd knows of it is not installed, and said so; with none installed, no password is asked for. **Requires root.**
- **`prune`** — Git has `git prune` for what nothing refers to any more; `rbm prune` stops, disables and removes the units whose `rbm.toml` is gone, after a directory was moved or deleted. `--dry-run` lists them, and with nothing to prune no password is asked for. **Requires root.**
- **`start`, `stop`, `restart`, `enable`, `disable`** — Act on the services named, or on a group of the workspace. A service that is as asked already, running, stopped, enabled or disabled, is left alone and said; where every one is, no password is asked for. **Require root.**
- **`status`** — One line per service, as in the [Quick start](#quick-start): its state, `RESTARTING` where the service manager starts a failed one again, what became of its unit file, how long it has been up, and what to do about one that fails, with how its last run ended and how often it was restarted. `--long` shows the full status from the service manager with the last log lines, and asks for root where this user may not read the journal, as `logs` does. `--machine` shows every unit rbm manages on the machine, whichever file declares it, grouped by that file. `--json` prints what is shown as one JSON document on stdout, the family with its workspaces or the machine's units, for a tool to read, with everything the service manager says of each unit besides: `active_state` and `load_state`, how long it has been active in `active_for_seconds`, how often it was started again in `restarts`, and how its last run ended in `result` and `exit`. A service in a restart loop has the state `restarting`, counted under `failed` as in the text and listed in `restarting`; `rbm submodule status --json` does the same for what is registered. `--watch` draws it all again every second until Ctrl+C, which ends it with exit code 0; on a terminal the screen is cleared first, and with `--json` one document comes each time. `--check` is for a script: it exits with `0` where every service shown is as its `rbm.toml` wants it, as `apply` would find nothing to do, and with `1` after an `error:` line that says to run `rbm apply` otherwise; with `--watch` the code is that of the last drawing. It needs no root, and takes neither `--long` nor `--machine`.
- **`logs`** — What the services wrote, each line with its time and its service, the journal under systemd and a file per service under launchd: in a viewer on a terminal, following until `q`; as plain lines without one or with `--recent`. `--lines N` says how many lines of the past come first, 100 by default. The journal of the machine is read by root and by a group such as `systemd-journal`: where this user may not, the password is asked for as by the commands that need root. See [Logs](#logs-rbm-logs).
- **`list`** — The unit names, one per line, for a script to read one from each. With `--machine`, every unit rbm manages on the machine.
- **`add`** — The wizard over the packages of the workspace, and with `--external` over what its source scripts bring in from outside. On a workspace that is not built it offers to run `rbm build` first. No root is needed unless `--apply`, or only root may write the `rbm.toml`. `--list` prints what could be added as JSON, and `--yes` writes a package named without a question. See [Adding services interactively](#adding-services-interactively-rbm-add).
- **`build`** — `colcon build` where the services run: the packages the named services run, built with `--packages-select` in the directory of each; without a name, every workspace of the tree whole. What follows `--` goes to colcon as it is, and its exit status is rbm's. See [Building](#building-rbm-build).
- **`submodule`** — What a workspace registers, in the way of `git submodule`. See [Submodules](#submodules).
- **`set`** — A panel over what a shell needs for ROS 2: the DDS variables, a default of `colcon build` and the shell completion, each a row with what the files have, changed one at a time and written together. `--recommended` takes the values rbm recommends without a question, and `ros2`, `completion` and `build` each do one of the three on their own; `wsl` turns systemd on in WSL. See [Setting up the shell](#setting-up-the-shell-rbm-set).
- **`upgrade`** — Brings the latest release to the rbm that runs, where `install.sh` put it: `/usr/local/bin` for all users, `~/.local/bin` for one. The installer of a release is built into the binary: it downloads the release, checks its `SHA256SUMS` and replaces the binary, and nothing else. With the latest release in place already nothing is downloaded and no password is asked for. `--releases URL` names another index, `--beta` brings the latest pre-release, and `--release` the latest release from a beta or a newer rbm. **Requires root for all users.** See [Upgrade](#upgrade).
- **`doctor`** — Checks the machine and the `rbm.toml` in reach in one go: the service manager, the ROS on the machine, the source scripts, the build, the commands the services run, the unit files and their state, the journal and the DDS variables of the shell. Each line says what is wrong and what to do, and the exit code is `101` with any error. `--json` prints the same as one document, for a tool to read. See [Health check](#health-check-rbm-doctor).

### Exit codes

| Code  | When                                                             |
| ----- | ---------------------------------------------------------------- |
| `0`   | It worked, or there was nothing to do                            |
| `1`   | With `rbm status --check`: a service is not as its file wants    |
| `2`   | The command line was wrong, as `clap` reports it                 |
| `101` | rbm could not do it; the error says what, and often what to do   |
| `130` | A question was cancelled with Esc or Ctrl+C                      |

`rbm status --long` runs `systemctl` and `launchctl` as they are, and exits with their status; `rbm logs` ends with the status of a `journalctl` or a `tail` that failed; `rbm build` does the same with `colcon`, and `rbm upgrade` with the installer of the release. `rbm doctor` exits with `101` when any of its checks is an error, and with `0` when there are warnings only.

`rbm apply` exits with `101` as well where a service it brought up did not stay up: a `warning:` line says how each ended, and the `help:` names `rbm logs` for it.

The columns of `rbm status` are as wide as their widest cell. In a terminal narrower than the table, the columns on the right are cut short with `...`: what to do about a failing service goes first, then the description; when the output goes to a file or a pipe, nothing is cut.

### Shell completion

Completion is dynamic. Each installed file is a small registration script that asks `rbm` for the current candidates, which keeps it in sync with the binary.

- Commands and options complete by their beginning, and options only where the command takes them and no value belongs.
- An option that takes a value offers its values, not more options: `rbm set ros2 --rmw <Tab>` gives `cyclonedds` and `fastrtps`, `--domain-id` the default and the domain of this shell, `--localhost-only` `0` and `1`, with `--rmw=cy<Tab>` too.
- A service completes by its beginning, by a word inside its name (`bri` for `soem-bringup`) or by scattered letters (`dlt` for `demo-nodes-py-listener`), from the nearest `rbm.toml` and its family.
- `rbm install <Tab>` offers the services, as `start` does, and so do `apply` and `uninstall`: after a service the services again, as many as named, and the options of the command after `--`.
- zsh and fish show what each candidate is: a service by its description or its command, and by the file it comes from when that is another one, a value by what it stands for.
- `--config` completes directories and the `rbm.toml` files inside them.
- `rbm add` offers the packages of the workspace, and with `--external` (`-e`) on the line those from outside it after them, the packages that came with ROS above all; only those with a launch file or an executable, as the wizard would skip the others. zsh and fish say where each one is from. What the source scripts bring in is read once a minute, so only the first Tab on a workspace waits for ROS.
- `rbm build` offers the services, and after its `--` the options of `colcon build` with what each does: where one takes packages, the packages of the workspace, where one takes a word, those words, `--executor=se<Tab>` too. rbm answers in about ten milliseconds, where the completion that colcon ships starts Python and takes well over a second for the packages.
- `rbm set build` offers `on` and `off` for each of its flags, and what colcon takes for the others, `off` with them; what the file has set already is said to be.
- `rbm submodule status` and `remove` offer the registered directories, and `add` the directories below the workspace, as they would be typed from here.
- Where a command has subcommands, `Tab` offers them with the options that go before them: `rbm set <Tab>` gives `ros2`, `completion`, `build` and `wsl`, then `--recommended`, `--force`, `--dry-run` and `--global`.
- Options come in blocks, what the command sets first: `rbm set ros2 --<Tab>` offers `--domain-id`, `--rmw` and `--localhost-only`, then `--force`, `--dry-run` and `--global`, then what every command takes, and `--help` last.

| Shell | Works after install                |
| ----- | ---------------------------------- |
| bash  | Immediately, on the next Tab       |
| zsh   | A new zsh session, or `exec zsh`   |
| fish  | A new fish session, or `exec fish` |

Where bash-completion is missing, `rbm set completion install` names the command that installs it, for the package manager of the machine: `sudo apt install bash-completion` on Debian and Ubuntu, `brew install bash-completion@2` on macOS.

Where a shell does not look by itself, `rbm` adds a small managed block to the startup file of each installed shell and removes it again on uninstall:

| Shell  | Startup file                                                          | The block arranges                                |
| ------ | --------------------------------------------------------------------- | ------------------------------------------------- |
| bash   | `~/.bashrc` and `~/.bash_profile`                                     | `~/.local/bin` on `PATH` (user install)           |
| zsh    | `~/.zshenv`                                                           | `PATH`, and the completion directory on `$fpath`  |
| fish   | `$XDG_CONFIG_HOME/fish/config.fish`, or `~/.config/fish/config.fish`  | `PATH` (user install)                             |

The files can also be managed by hand, under `rbm set completion`. A file in place as rbm would write it is left as it is and said to be unchanged, and with every one in place `--global` asks for no password:

```bash
rbm set completion generate bash             # print the script
rbm set completion install --user            # user directories, plus startup files
rbm set completion install --user --no-rc    # files only
rbm set completion install --user --shell zsh --shell fish
rbm set completion install --global          # /usr/local/share, /etc/fish (root)
rbm set completion uninstall --user
```

To load the script from a startup file instead, without installing anything:

```bash
source <(RBM_COMPLETE=bash rbm)    # bash
source <(RBM_COMPLETE=zsh rbm)    # zsh, after compinit
RBM_COMPLETE=fish rbm | source    # fish
```

### Scoping: the nearest `rbm.toml`

Every command works on the nearest `rbm.toml`: the one in the current directory, or in the nearest directory above it. A directory anywhere below a workspace belongs to it.

<img src="docs/screenshots/no-config.png" width="1007" alt="rbm list stops with: error: no rbm.toml was found in /home/ros or any directory above it, and a help line that names rbm init, --config, --user and --global">

Three options name another file. Each goes before or after the command name, and one given after it wins. `rbm init` takes the same options to say where to write.

| Option                  | Works on                                                           |
| ----------------------- | ------------------------------------------------------------------ |
| `--config FILE` (`-c`)  | That file alone, wherever it is                                    |
| `--user`                | The `rbm.toml` in the home directory, as if the command ran there  |
| `--global`              | `/etc/rbm/rbm.toml`, as if the command ran there                   |

### Submodules

A workspace can register directories below it that have an `rbm.toml` of their own, the way a Git repository has submodules.

- From the directory that registers them, a command without service names acts on its own services and on those of every registered submodule, recursively.
- The path may go as deep as it needs to: `src/driver_ws` is a workspace two directories down, and what it registers in turn is followed as well.
- From inside one of them, the same command acts on that workspace alone, and on what it registers.
- Either way, a service of any of them can be named: `rbm restart driver-node` works from both directories.
- `rbm status` and `rbm list` show the own services first, then the rest of the family after a divider, those of the files above included, registered or not.
- A registered directory that is not there, or whose `rbm.toml` cannot be read, is only warned about: the command goes on with the workspaces that are.
- `rbm init` inside a workspace asks whether to register the new file in the one above; `--force` answers yes.

`rbm submodule` lists what is registered, one line per directory, in the way of `git submodule`. Without a subcommand, or with `status [PATH…]`, one line for every registered directory, as `git submodule status` writes them; what a registered workspace registers in turn follows below it. A path keeps what it names, with the way down to it. With `--json` the same tree comes as one JSON document on stdout, each directory with its state and its services, for a tool to read.

<img src="docs/screenshots/submodule.png" width="988" alt="rbm submodule prints a tree: perception with its services vision and detection, the driver workspace it registers in turn, a registered directory that has no rbm.toml, and one whose file cannot be read, with the reason">

- A space marks a workspace, `-` a directory without an `rbm.toml`, and `!` one whose file cannot be read; in brackets are the services of its own file.
- `add PATH…` registers a directory below the workspace that has an `rbm.toml`, named by its path from here. The entry goes into the file above, comments and all. One without a file gets one, as `rbm init` writes it, when agreed to. With nothing named, the directories below that have a file and are not registered yet are offered, to tick any number of them.
- `remove PATH…` takes directories out of the list again. Nothing is uninstalled: `rbm uninstall` in their directories does that.

## Adding services interactively (`rbm add`)

Instead of hand-writing service entries, run the wizard: it looks into the packages that the source scripts bring in, through the ROS command line, and writes the entries for you, around the comments already there.

```bash
rbm add                             # pick packages interactively
rbm add demo_nodes_py               # add one package (path or name)
rbm add --all-packages              # add every package in the workspace
rbm add --external foxglove_bridge  # add a package that came with ROS
rbm add --apply demo_nodes_py         # add one package, then deploy the workspace
```

The flow:

1. **Choose packages** — with no `TARGET`, the packages installed under the workspace are offered, to tick any number of them: those with a launch file or an executable, since the wizard could do nothing with the others. With `--external`, what the source scripts bring in from outside follows after them: the packages that came with ROS, above all. Typing narrows the list down, the arrows, PgUp and PgDn move in it, space ticks, and the title says which part of a long list is on the terminal. A package name, or a path inside the workspace, selects the package it belongs to; `--all-packages` takes every one that is offered. Tab completes the same names, `--external` included.
1. **Choose how to run each package** — the questions of a package start here, with nothing asked before them: any number of its launch files and of the executables that `ros2 run` would find, space to tick, a service for each. The first way is ticked from the start, so Enter alone runs the package as it is; a package with nothing ticked is skipped.
1. **Arguments** — for a launch file, every argument is asked for with its default offered, and becomes `name:=value`. For an executable on ROS 2, parameters are typed as `key:=value`, one per line, and a parameter file of the package can be picked as `--params-file`.
1. **Name and describe** — each service is named after its package, with hyphens: `demo_nodes_py` becomes `demo-nodes-py`, with the executable appended for an executable, and with the launch file appended when the package has more than one, since they would all be named the same. The description defaults to the package, with the executable or the launch file after it. A name that another service of the same run has already is asked for again.
1. **Conflicts** — a name that is in the file already: overwrite it, overwrite it and the ones that follow, skip it, or skip it and the ones that follow.
1. **Preview and write** — the services are listed with their commands, and the last question names the file they go to by its path. Where other configs are there that this user may write, the files above the workspace's, the one in the home directory and the one of the whole machine, the file is chosen there instead; a service written to another of them takes the source scripts it was found through, of its own. With `--config`, `--user`, `--global` or `--yes` it is the file named, or the workspace's own. With `--apply`, `rbm apply` runs afterwards on the file they went to, which needs root: the password is asked for before the first question, so that the wizard does not have to start over. The same goes for an `rbm.toml` that only root may write.

Each question of a package that has a default has two choices under it, `all defaults of this package` and `all defaults, this package and all that follow`: how to run it, an argument of a launch file that has a default, a parameter, the parameter file, the name and the description of a service. Either one ends the questions from there: the package runs its first way to run, passes no parameter and no parameter file, takes the name and the description it would be given anyway, and leaves every launch argument to the launch file. An argument without a default is asked for all the same. In the list of ways the two are rows to tick beside the ways, and one of them ticked wins over whatever else is ticked. The second choice holds for every package that follows, so a long list needs one answer, and the last package is not offered it. Without a terminal, a choice is taken by typing its words. A default stands dim where the answer goes, and what is left of it after what is typed, as a shell suggests: Enter takes it, Tab or → takes the rest as typed, and from there the line is edited as in a shell, ← and → moving through it, a word at a time with Ctrl.

A question of the wizard is cancelled with Esc or Ctrl+C, and with it the wizard: nothing is written, and rbm exits with `130`. A yes/no question that is cancelled takes no answer at all, where one that nobody is there to answer takes its default.

A tool with an interface of its own, such as an editor, stands in for the person at the terminal. `rbm add --list` prints what the wizard would offer, every package with its launch files and executables, the arguments of each launch file with its default, the name and the description its service would be given, and whether the workspace is built, as one JSON document on stdout. What the wizard would ask is said on the command line instead, for a package that is named, and with `--yes` (`-y`) nothing is asked at all:

```bash
rbm add --list                                   # what could be added, as JSON
rbm add demo_nodes_py --launch talker.launch.py --argument period:=2 --yes
rbm add demo_nodes_py --run talker --param rate:=10 --params-file demo_params.yaml --name talker-node --yes
rbm add --all-packages --yes                     # every package, each its first way and its defaults
```

Under `--yes` the service takes the first way to run it unless `--launch` or `--run` names one; every launch argument is left to the launch file unless `--argument NAME:=VALUE` gives it, and no parameter is passed unless `--param KEY:=VALUE` or `--params-file` gives one, the file being one of the package's; the name and the description are the ones the wizard would work out unless `--name` or `--description` says another. What has no default is refused, as a launch argument without one, with the file as it was; so is a service of that name that is in the file already, unless `--replace` says to overwrite it or `--name` gives another. With `--all-packages`, one that is in the file already is passed over with a note. Without `--yes`, what the command line says stands in for its question and the wizard asks the rest.

The source scripts are sourced in a clean environment, which is what a service gets, so that what the wizard finds is what the unit will run. Sourcing is the slow part, so what they bring in is kept for a minute under `$XDG_CACHE_HOME/rbm` (`~/.cache/rbm` by default): a rebuilt or edited workspace is noticed at once, and the next Tab or list is instant. The packages and their executables are read from the filesystem the way ROS reads them; of the ROS command line itself only `ros2 launch --show-args` is asked, for the arguments of a launch file. A launch file is looked for anywhere under `share/<package>`, where `ros2 launch` finds one: every `*.launch.py`, `*.launch.xml`, `*.launch.yaml` and `*.launch.yml`, and below a `launch` directory every `.py`, `.xml`, `.yaml` and `.yml`; a parameter file is every `*.yaml` and `*.yml` there that is no launch file. In ROS 1, a launch file below `launch/` is written by its path, which `roslaunch` takes as well as a name at the top, and an executable is whatever `rosrun` would find: under `lib/<package>` or in the package itself.

The packages of the workspace come first. Anything from outside it is offered only with `--external`, after them. A workspace that was never built has no `install/setup.bash` yet: the wizard looks past the script that is missing, with a warning, into the ones that are there, so `rbm add --external` works before the first `colcon build`. A workspace with sources and none of them installed is not built: the wizard asks whether to run `rbm build` now, yes by default, and goes on with what that installs, and where nobody could answer, or under `--yes`, it stops with `error: the workspace is not built` and says to run `rbm build`, then `rbm add`. A service for a package from outside the workspace is written with `source_scripts` of its own, so that it does not depend on the workspace being built, as the [example configuration](#example-toml-configuration) does by hand.

Example generated entry:

```toml
[[services]]
name = "foxglove-bridge"
command = "ros2 launch foxglove_bridge foxglove_bridge_launch.xml port:=8765"
description = "foxglove_bridge"
source_scripts = ["/opt/ros/jazzy/setup.bash"]
```

## Building (`rbm build`)

`colcon build` builds a whole workspace, and takes a package by its name in the directory of the workspace. What is usually wanted is one package: the one a service runs. `rbm build` finds it from the service's command and builds it where the service runs.

```bash
rbm build                           # every package, of this workspace and of those it registers
rbm build demo-talker               # the package the service runs, with --packages-select
rbm build soem-bringup chassis      # as many as named, one build per directory
rbm build chassis -- --symlink-install   # what follows `--` goes to colcon as it is
rbm build --dry-run chassis         # lists the commands and builds nothing
```

A service is named as everywhere else, by its unit or without the suffix, and Tab completes the names. The package is read from the command, as `ros2 launch PKG …`, `ros2 run PKG …`, `rosrun PKG …` and `roslaunch PKG …` name it, and must be in the sources of the workspace; a service that runs a package which came with ROS, as `foxglove_bridge`, has nothing to build here and is refused by name, where colcon would only warn that it knows nothing of the package. A service runs where its `rbm.toml` is, and so does its build: the services of a file share one. Everything is settled before anything runs.

The build runs in the environment of this shell, with the source scripts of the file sourced first, as a service sources them, except for those inside the workspace: those are what the build is about to make. A script from outside that is not there is warned of and left out. What colcon prints is shown as it comes, and its exit status is rbm's: a build that fails stops there. `--packages-select` after `--` is refused beside named services, since colcon takes the last one it is given and the services would be left out.

Without a service, every workspace of the tree is built whole: this one first, then the ones it registers. That is the build `rbm add` offers for a workspace that is not built yet. After the `--`, Tab offers the options of `colcon build` that rbm knows, each with what it does, and what takes packages offers the packages of the workspace. `RBM_COLCON` names another program to run in place of colcon, for tests.

The defaults of colcon apply as well: an option written by [`rbm set build`](#defaults-for-colcon-build-rbm-set-build) is used by `rbm build` and by a plain `colcon build` alike, and what follows `--` wins over it.

## Setting up the shell (`rbm set`)

`rbm set` opens a panel of what a shell needs to work with the services, each setting a row with what the files have now: the DDS variables, the defaults of `colcon build`, and the completion of each shell; on WSL, systemd as well. The files are this user's; with `--global` they are those of the machine, and the password is asked for before the panel opens.

```bash
rbm set                  # the panel
rbm set --recommended    # the values rbm recommends, without a question
rbm set --dry-run        # the panel too, where saving only lists what would be written
```

- The arrows move, PgUp and PgDn by a page, and typing narrows the rows, as in the lists of [`rbm add`](#adding-services-interactively-rbm-add). Enter changes the row under the cursor: a list of its values, or a line to type with them under it. `unset` takes the setting out of the files, and a value that makes no sense is said there and asked again.
- Nothing is written until the panel is saved, on its **`save`** row or with **Ctrl+S**. A changed row shows what will be written and what is there now, as `0 (was 42)`, and the title says how many rows there are to write. Esc leaves without writing, after asking where a row was changed.
- Three rows set every setting at once: **all recommended**, the values rbm recommends; **all defaults**, what ROS 2 and colcon start with, written out; **all clear**, nothing of rbm's left in the files.

| Setting               | What rbm recommends                                             |
| --------------------- | --------------------------------------------------------------- |
| `ROS_DOMAIN_ID`       | The domain the nearest `rbm.toml` gives its services, else `0`  |
| `RMW_IMPLEMENTATION`  | `rmw_cyclonedds_cpp`, where CycloneDDS is installed             |
| `ROS_LOCALHOST_ONLY`  | `1`, the traffic of ROS stays on this machine                   |
| `--symlink-install`   | On: the sources are linked into the install                     |
| Shell completion      | Installed, for the shells that are without it                   |
| systemd in WSL        | On, on WSL: systemd starts with it and runs the services        |

Where nobody can answer, as with `--recommended`, `--force` or without a terminal, the recommended values are written.

`--recommended`, `--global`, `--force` and `--dry-run` are the options of `rbm set` itself, and go before or after a subcommand. The subcommands do one of the three each, with options in place of the rows: `ros2` below, `completion` and `build`; `wsl` turns systemd on in WSL, below as well.

## ROS DDS environment (`rbm set ros2`)

`rbm set ros2` writes the ROS DDS variables into the startup files of the user's shells, for the terminals where `ros2 topic echo` and the like run. The services get theirs from the `environment` of `[default]` instead.

The options of a subcommand go after its name, and one given before it is refused with a tip that says where it goes.

- `ROS_DOMAIN_ID`
- `RMW_IMPLEMENTATION`, as `cyclonedds` or `fastrtps` stands for it
- `ROS_LOCALHOST_ONLY`

### When to use it

The classic mismatch: Foxglove shows the topics, because it looks through the Foxglove Bridge service, while `ros2 topic list` in a terminal shows none, because the shell is on another domain or middleware than the services. `rbm set ros2` writes those three variables into the shells, with the values the services run with; the [FAQ](#faq) has the whole story.

### What gets written

Only what was asked for is written. A flag given without a value, or no flag at all, takes its default after a confirmation. `cyclonedds` and `fastrtps` are short for the two middleware implementations ROS 2 ships with.

| Option                     | Variable                                     | Default                    |
| -------------------------- | -------------------------------------------- | -------------------------- |
| `--domain-id [N]`          | `ROS_DOMAIN_ID`                              | `0`                        |
| `--rmw [NAME]`             | `RMW_IMPLEMENTATION`                         | `rmw_cyclonedds_cpp`       |
| `--localhost-only [0\|1]`  | `ROS_LOCALHOST_ONLY`                         | `1`                        |

```bash
rbm set ros2                                 # asks, then writes the three defaults
rbm set ros2 --domain-id 42                  # only ROS_DOMAIN_ID
rbm set ros2 --domain-id 42 --rmw fastrtps   # the domain and the middleware
rbm set ros2 --dry-run --domain-id 42        # lists the files and the lines, writes nothing
rbm set ros2 --global                        # /etc/profile and /etc/environment
```

### Files touched and safety

`~/.bashrc`, `~/.bash_profile` (or `.profile`), `~/.zshrc` and the `config.fish` of fish, `$XDG_CONFIG_HOME/fish/config.fish` when `XDG_CONFIG_HOME` is set and `~/.config/fish/config.fish` otherwise: those of the shells that are installed, or whose file is there already. `--global` writes `/etc/profile` and `/etc/environment` instead, as root. A startup file that only root may write is written as root too: the password is asked for before the first question.

- **Existing assignments change in place.** An assignment a file already has is changed where it is, never duplicated.
- **The rest goes into one block of rbm's**, at the end of the file, which `rbm set ros2` finds again next time.
- **`--dry-run` lists every file and the line it would get**, and writes nothing.

`rbm set completion` manages the shell completion, which is [dynamic](#shell-completion): `generate SHELL` prints the script of one shell, `install` puts the files where bash, zsh and fish look and adds the startup-file hook some need, and `uninstall` removes both. `--user` and `--global` choose between the files of this user and those of the machine, `--shell` names the shells instead of all three, `--no-rc` leaves the startup files alone, and `--root DIR` stages everything under a directory, for packages.

### Defaults for `colcon build` (`rbm set build`)

`colcon build` reads its defaults from one YAML file, and `rbm set build` writes options into it, so that every `colcon build` of this user uses them, the ones of [Building](#building-rbm-build) too:

```bash
rbm set build --symlink-install                 # from now on the sources are linked, not copied
rbm set build --executor sequential --parallel-workers 4
rbm set build --cmake-args "-DCMAKE_BUILD_TYPE=Release"
rbm set build                                   # shows what is set, as the options are typed
rbm set build --symlink-install off             # taken out of the file again
rbm set build --global --symlink-install   # for every user of the machine
```

| Option                           | The option of colcon   | What the file gets                          |
| -------------------------------- | ---------------------- | ------------------------------------------- |
| `--symlink-install [ON\|OFF]`    | `--symlink-install`    | `symlink-install: true`                     |
| `--merge-install [ON\|OFF]`      | `--merge-install`      | `merge-install: true`                       |
| `--continue-on-error [ON\|OFF]`  | `--continue-on-error`  | `continue-on-error: true`                   |
| `--executor <EXECUTOR\|OFF>`     | `--executor`           | `executor: sequential`                      |
| `--parallel-workers <N\|OFF>`    | `--parallel-workers`   | `parallel-workers: 4`                       |
| `--cmake-args <ARGS\|OFF>`       | `--cmake-args`         | `cmake-args: [-DCMAKE_BUILD_TYPE=Release]`  |
| `--cmake-target <TARGET\|OFF>`   | `--cmake-target`       | `cmake-target: install`                     |

- **The file is the one colcon reads**: the one `COLCON_DEFAULTS_FILE` names, else `defaults.yaml` under `COLCON_HOME`, else `~/.colcon/defaults.yaml`. The options go under its `build` key, named as colcon names them, without their dashes. What is there is changed on its line, and the rest of the file stays as it is, comments and other verbs included.
- **`off` takes an option out of the file.** An option that is not in the file is no default: `false` there would only say what colcon starts with. When the last one is taken out, the `build` block goes with it.
- **A file colcon cannot read is refused**, rather than written into: colcon skips one that is not YAML or not a mapping of verbs, and so would lose what was added.
- **For the whole machine**, `--global` writes `/etc/colcon/defaults.yaml`, as root, and points the shells of the machine at it with `COLCON_DEFAULTS_FILE` in `/etc/profile` and `/etc/environment`, in the block of rbm's: colcon has no file of its own for a machine. After a new terminal, every `colcon build` reads that file, whichever user runs it; in a shell pointed at it, `rbm set build` without `--global` refuses to write it and says why. A `colcon_defaults.yaml` in a workspace is read by colcon on top of it, for what is true there.

The options of `set build` go after `build`, as `rbm set build --dry-run`.

### WSL (`rbm set wsl`)

WSL runs no systemd by default, so `rbm apply` has nothing to start the services with. `rbm set wsl` turns it on: it writes `systemd=true` into the `[boot]` section of `/etc/wsl.conf`, the file Windows reads when WSL starts, and asks for the password as every file of the machine does. Every other line of the file stays as it is, CRLF line endings included; where the key is there with another value it is changed on its line. On WSL the panel of `rbm set` has it as a row, which `all recommended` turns on, and `rbm set --recommended` writes it without a question. Elsewhere the command is refused, and `--force` writes the file anyway.

```ini
[boot]
systemd=true
```

WSL reads the file when it starts, so the change waits for a restart: `wsl --shutdown` in PowerShell, then open the shell again. `rbm set wsl` says so when it is done.

## Logs (`rbm logs`)

```bash
rbm logs                  # every service, in a viewer on a terminal
rbm logs talker listener  # the services named
rbm logs --recent         # the last lines, printed plain
rbm logs --lines 40       # more of the past to start with
```

On a terminal `rbm logs` is a viewer over the last `--lines N` lines (100 by default) of the services and what they write next, each line `<time> <service> <message>`: the time dim, the service in a color of its own, and the message red for an error and yellow for a warning where the journal knows the priority. Long lines wrap, and what a service printed for a terminal is shown as a terminal would show it, the text of a hyperlink kept and its escapes not.

<img src="docs/screenshots/logs.png" width="1235" alt="rbm logs shows twelve lines of four services, each the dim time, the service in a color of its own and its message, a warning in yellow and an error in red, and under them a status line with the keys and the services">

- **Scroll back** with the arrows, PgUp, PgDn, Home and End: following pauses, and the status line counts what came since, `following paused, 12 new lines · End to follow again`. End follows again.
- **Filter** with `/`: type what a line is to contain, Enter applies it, Esc cancels; Esc with nothing typed clears the filter.
- **Wrap** with `w`: a long line over several rows, or on one, cut with `...`.
- **Leave** with `q` or Ctrl+C: the screen is as it was.

Without a terminal, or with `--recent`, the same lines are printed plain, one per line, `HH:MM:SS SERVICE MESSAGE`, for a script to read. The time is that of the entry in the journal; under launchd the log is a file that keeps no times, and the time is when the line was read.

## Health check (`rbm doctor`)

`rbm doctor` checks this machine and the `rbm.toml` in reach in one pass, and says of each thing whether it is as it should be: that systemd runs, launchd on macOS; which ROS is installed; that every script of `source_scripts` is there; that every workspace with packages is built; that the command of every service is found after sourcing; that every unit file is in place as its file describes it, and its service as its file wants it; whether this user may read the journal; and whether `ROS_DOMAIN_ID`, `RMW_IMPLEMENTATION` and `ROS_LOCALHOST_ONLY` mean the same in this shell as for the services. It needs no root, no network and no password, changes nothing, and takes the file options every command takes. With no `rbm.toml` in reach the machine is checked alone, and one warning says so.

```text
    Checking /home/ros/robot_ws/rbm.toml and this machine
     [     ok] systemd 255 is running
     [     ok] ROS 2 Jazzy at /opt/ros/jazzy
     [     ok] the workspace is built: install/setup.bash
     [  error] source script /opt/ros/humble/setup.bash does not exist
               help: point `source_scripts` at a script that is there: the `setup.bash` of a ROS, or of a workspace that is built
     [     ok] 4 of 4 commands found after sourcing
     [  error] talker.service is not as its file describes it
               help: run `rbm apply`
     [warning] this shell has ROS_DOMAIN_ID=7, the services get 42
               help: run `rbm set ros2`
    Finished 7 checks: 4 ok, 1 warning, 2 errors
```

Each check is one line, `ok`, `warning` or `error`, with a `help:` line where there is something to do; `--verbose` adds what each one looked at. The exit code is `101` with any error and `0` otherwise, warnings or not, so a script can tell. `--json` prints the same checks as one document on stdout, for the VS Code extension and other tools:

```json
{
  "summary": { "checks": 7, "ok": 4, "warnings": 1, "errors": 2 },
  "checks": [
    { "name": "manager", "status": "ok", "message": "systemd 255 is running", "help": null },
    { "name": "talker.service", "status": "error", "message": "talker.service is not as its file describes it", "help": "run `rbm apply`" }
  ]
}
```

`status` is `ok`, `warning` or `error`, and `help` is `null` where there is nothing to do.

## Init

Run in the root of your ROS workspace:

```bash
cd ~/robot_ws
rbm init
```

<img src="docs/screenshots/init.png" width="702" alt="rbm init writes rbm.toml and notes that rbm add adds services, which rbm apply then starts">

Generates:

- `./rbm.toml` — how the services run, and nothing running yet, laid out like the file ROS2 Systemd Manager scaffolds: notes on what a service can say and on the commands, a commented example of each kind of service, and `[default]` filled in from the ROS installation under `/opt/ros` and the `ROS_DOMAIN_ID` the shell has, with more variables and settings that robots often set commented in, ready to take in by removing the `#` in front. The file names no account and no shell: the services run as whoever deploys them, in that user's group, home and login shell. A service is added by `rbm add`, or by filling in an example. On macOS the file is for launchd, with `[launchd]` in place of `[systemd]`.

For a workspace whose services `rbm add` will write, `rbm init --minimal` gives a short file instead: the commands, one commented service with every key, and the same sections, without the notes and the four examples.

To see rbm run before there is a workspace, `rbm init --demo` writes a file whose two services are the demo nodes of ROS 2, `talker` and `listener`, and nothing else. It follows the rules of `rbm init`, so an existing `rbm.toml` is only written again with `--force`, and it needs the ROS found to have the package: where `demo_nodes_py` is not installed, as on a `ros-base` install, it stops with the package to install, `sudo apt install ros-<distro>-demo-nodes-py`. It writes, with a comment on each part:

```toml
[default]
restart = "on-failure"
restart_sec = 3
source_scripts = ["/opt/ros/jazzy/setup.bash"]

[[services]]
name = "talker"
command = "ros2 run demo_nodes_py talker"
description = "ROS 2 demo: publishes Hello World"

[[services]]
name = "listener"
command = "ros2 run demo_nodes_py listener"
description = "ROS 2 demo: hears what the talker says"
```

The ROS installation is the one the shell already sourced or the only one installed. ROS 2 and ROS 1 are found the same way, since all a workspace needs from either is its `setup.bash`; what follows it differs. A ROS 2 workspace is built by colcon into `install`, a ROS 1 one by catkin into `devel`, and ROS 1 needs a master before anything else runs, so its examples start with a commented `roscore` service.

An existing `rbm.toml` is only written again with `--force`. `--user` and `--global` write `~/rbm.toml` and `/etc/rbm/rbm.toml`, the latter as root. Inside a workspace, `rbm init` asks whether to register the new file in the one above. The [example configuration](#example-toml-configuration) shows the examples filled in, with two demo nodes more.

## TOML reference

**Sections:** `submodules`, `[systemd]` or `[launchd]`, `[apply]`, `[default]`, `[[services]]`. A file has one manager, named by its section; with neither, it is for the one of the machine it is on, systemd on Linux and launchd on macOS.

### `systemd` — where the units go

| Key          | Default                | What it says                                    |
| ------------ | ---------------------- | ----------------------------------------------- |
| `unit_dir`   | `/etc/systemd/system`  | Where the unit files go                         |
| `wanted_by`  | `multi-user.target`    | The target that brings the services up at boot  |

### `launchd` — where the plists go

| Key          | Default                   | What it says                                        |
| ------------ | ------------------------- | --------------------------------------------------- |
| `plist_dir`  | `/Library/LaunchDaemons`  | Where the plists go                                 |
| `log_dir`    | `/Library/Logs/rbm`       | Where each service writes its log, as `<name>.log`  |

Under launchd `restart` and `restart_sec` are written as `KeepAlive` and `ThrottleInterval`, with `always`, `on-failure` and `never` the policies; `requires` sets the order `rbm apply` starts the services in; and a service takes no `options` and no `unit` keys, as launchd has no settings to pass on: one that needs capabilities runs as root.

### `apply` — what apply waits for

How `rbm apply` makes sure that what it started is still up. After the last service is started, or restarted with a unit file written again, rbm waits and then asks the service manager once: a service that is active then stayed up, and one that is not is said with how it ended, as `exited with status 3, restarting`. `rbm apply` exits with 101 where any did not.

| Key           | Default | What it says                                                                           |
| ------------- | ------- | -------------------------------------------------------------------------------------- |
| `confirm_sec` | `2`     | How long to wait before a service that was started counts as up; `0` waits for nothing |

`rbm apply --wait SEC` sets the wait for one run. A service that starts only on demand is not waited for unless it is named, a dry run waits for nothing, and `rbm add --apply` waits as `rbm apply` does.

### `default` — what every service takes

The defaults of every service. Apart from `shell`, every key can be set on one service alone.

| Key               | Default           | What it says                                                                                                                                                            |
| ----------------- | ----------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `user`            | whoever runs rbm  | The account the services run as: the user who asked for root when `sudo` runs it                                                                                        |
| `group`           | of `user`         | The group the services run as: the primary group of the account                                                                                                         |
| `home`            | of `user`         | Its `HOME`: the home directory of the account                                                                                                                           |
| `shell`           | of `user`         | The shell that sources `source_scripts` and runs `command`: the login shell of `user` when it is Bash, Zsh, a POSIX shell such as `sh`, or Fish; `/bin/bash` otherwise  |
| `restart`         | `on-failure`      | `Restart=` of the units                                                                                                                                                 |
| `restart_sec`     | `3`               | `RestartSec=` of the units                                                                                                                                              |
| `source_scripts`  | `[]`              | Scripts a shell sources before it runs a command. Relative to the directory of the `rbm.toml`                                                                           |
| `environment`     | `{}`              | Variables for every service, as `{ KEY = "value" }`                                                                                                                     |

A variable is a string, an integer or a boolean. A service adds its own with `environment = { KEY = "value" }`, on top of these or in place of their values. TOML 1.0, which is what editors check, keeps an inline table on one line. To spread one over several lines, write a key on each, `environment.KEY = "value"` under `[default]`, or as a `[default.environment]` table: all three read the same, and the inline table is not mixed with the lines in one table. rbm reads TOML 1.1 as well, where an inline table may run over several lines, with comments inside and a comma after the last entry; a list always could. What rbm writes itself, by `rbm init`, `rbm add` or `rbm submodule add`, stays within TOML 1.0, which an editor takes without a word.

Without `user`, the services run as whoever runs `rbm`, also when `rbm` asks for root itself, and take the group and the home of that user: a file that names no account works for whoever deploys it. The line a unit runs is written in the dialect of `shell`: `source` for Bash, Zsh and Fish, `.` for the POSIX shells. That is why the login shell of an account is taken only when it is one of those: `root`, whose shell is often `nologin`, and an account with a C shell or no shell at all get `/bin/bash`. Whichever shell it is, the command itself always runs in Bash. The source scripts are read by the shell itself, so each has to be written in its dialect, as `setup.bash` is for Bash, `setup.sh` for `sh` and `setup.fish` for Fish, the way ROS 2 ships them. A relative path in `source_scripts` starts at the directory of the `rbm.toml`.

### `submodules` — the workspaces below

Directories below this one that have an `rbm.toml` of their own, at any depth. The commands run here cover their services too. See [Submodules](#submodules).

### Service entries

A service becomes `<name>.service`, a daemon called `<name>` under launchd. Only `name` and `command` are needed, and it runs where its `rbm.toml` is: a relative path in it starts there.

| Key                                        | Needed  | Default         | What it says                                                                                        |
| ------------------------------------------ | ------- | --------------- | --------------------------------------------------------------------------------------------------- |
| `name`                                     | yes     |                 | The service is `<name>.service`, and is called that on the command line with or without the suffix  |
| `command`                                  | yes     |                 | What runs once `source_scripts` are sourced, as it would be typed                                   |
| `description`                              | no      | the unit name   | What systemd shows for the unit                                                                     |
| `requires`                                 | no      | `[]`            | Services of the same file that must be up first: `Requires=` and `After=`                           |
| `options`                                  | no      | `{}`            | Settings of the `[Service]` section as `{ Key = "value" }`, a `Key=value` line each                 |
| `unit`                                     | no      | `{}`            | Keys of the `[Unit]` section as `unit.Key = "value"`, a `Key=` line each after those of rbm         |
| `user`, `group`, `home`, `source_scripts`  | no      | of `[default]`  | What `[default]` says, for this service alone; `source_scripts` in place of its list                |
| `environment`                              | no      | of `[default]`  | Variables on top of the `environment` of `[default]`, as `{ KEY = "value" }`                        |
| `restart`, `restart_sec`                   | no      | of `[default]`  | `Restart=` and `RestartSec=` for this unit alone, in place of `[default]`                           |
| `enable`                                   | no      | `true`          | Whether to start on boot                                                                            |
| `start`                                    | no      | `auto`          | `manual`: started only when named, and not on boot                                                  |
| `stop`                                     | no      | `auto`          | `manual`: stopped, disabled or removed only when named, and left running by `apply`                 |

`options` holds each setting once, as a table does: one that systemd takes several times, such as `ExecStartPre`, combines them on one line, through `/bin/sh -c`; variables go in `environment`. As with `environment`, `options = { Key = "value" }` on one line, `options.Key = "value"` on a line each and a `[services.options]` table read the same.

`unit` names the keys of the `[Unit]` section as systemd does, with a capital letter first: `unit.After = "docker.service"`, or an array of names, which make one `Key=` line each after the lines of rbm, in the order written. No key is written twice: the names of `After` and `Wants` join the lines rbm writes, and `Description` and `Requires` are refused, as the `description` and the `requires` of the service say what goes there. As with `options`, `unit.Key = "value"` on a line each and a `[services.unit]` table read the same.

#### On-demand and keep-running services

- **`start = "manual"`** — "start this on demand." The unit is written, but `apply`, `start`, `enable` and `restart` leave it out, and it does not start on boot. Bring it up with `rbm start <name>`, or include it with `--all`.
- **`stop = "manual"`** — "keep this running." `stop`, `disable`, `apply` and `uninstall` leave it running unless its configuration changed. To stop it anyway, name it or pass `--all`.
- **`enable = false`** — started, but not on boot.

### Example TOML configuration

```toml
# Directories below this one that have an rbm.toml of their own, at any depth.
# The commands run here cover their services too.
submodules = ["perception", "src/driver_ws"]

# Where the unit files go and what brings them up at boot: the defaults.
[systemd]
unit_dir = "/etc/systemd/system"
wanted_by = "multi-user.target"

# What every service takes, unless one of them says otherwise.
# Set `user = "root"` on a service to force that one to run as root.
[default]
user = "ros"
group = "ros"
home = "/home/ros"
shell = "/bin/bash"
restart = "on-failure"
restart_sec = 3
# Sourced before a command runs; a relative path starts at this directory.
source_scripts = ["/opt/ros/jazzy/setup.bash", "install/setup.bash"]
# Variables for every service, a key on a line each. A service adds its own with `environment = { KEY = "value" }`.
environment.ROS_DOMAIN_ID = 42
environment.ROS_LOCALHOST_ONLY = "1"

# Example of a service that:
#  - is kept running by `stop = "manual"`: apply and uninstall leave it alone
#  - runs a globally installed package (foxglove_bridge from /opt/ros), so it carries
#    its own `source_scripts` and does not depend on this workspace being built
[[services]]
name = "foxglove-bridge"
command = "ros2 launch foxglove_bridge foxglove_bridge_launch.xml"
description = "ROS2 Foxglove Bridge"
# Optional: default false. Left running by apply and uninstall, as a bridge
# clients stay connected to. Stop or restart it on demand: `rbm stop foxglove-bridge`.
stop = "manual"
# Optional: in place of the `source_scripts` of [default], for a globally installed package.
source_scripts = ["/opt/ros/jazzy/setup.bash"]

# Example of a service that:
#  - requires specific capabilities (CAP_NET_RAW, CAP_NET_ADMIN) to run without root
[[services]]
name = "soem-bringup"
command = "ros2 launch soem_bringup bringup.launch.py"
description = "ROS2 Simple Open EtherCAT Master Bringup (https://github.com/AIMEtherCAT/EcatV2_Master)"
# Optional: default false. When "root", this service runs as root.
user = "ros"
# Example of granting specific capabilities to a service without running as root.
options.CapabilityBoundingSet = "CAP_NET_RAW CAP_NET_ADMIN"
options.AmbientCapabilities = "CAP_NET_RAW CAP_NET_ADMIN"

# Example of a service that:
#  - depends on another service (soem-bringup)
#  - may perform dangerous operations (e.g. motor control), and
#  - should not start on boot (enable = false), and
#  - should not be started with the other services (start = "manual")
[[services]]
name = "infantry-chassis"
command = "ros2 launch infantry_controller infantry_chassis.launch.py"
description = "ROS2 Infantry Chassis Controller"
requires = ["soem-bringup"]
# Optional: default false. Not started by apply, start, enable or restart: on demand
# with `rbm start infantry-chassis`, or included with `--all`.
start = "manual"
# Optional: default true. Start on demand, do not start on boot.
enable = false

# Example of a service that uses CPU affinity to restrict which cores it can
# run on.
[[services]]
name = "sp-vision-autoaim"
command = "ros2 launch sp_vision_launch sp_vision.launch.py config:=sentry.yaml"
description = "TongjiSuperPower/sp_vision_25 Auto Aim (via self defined sp_vision_launch)"
options.CPUAffinity = "1 2 3"  # Example of setting CPU affinity for a service

# The demo nodes of ROS 2: talker is as simple as a service gets.
[[services]]
name = "talker"
command = "ros2 run demo_nodes_cpp talker"
description = "ROS 2 demo: publishes Hello World"

[[services]]
name = "listener"
command = "ros2 run demo_nodes_cpp listener"
description = "ROS 2 demo: hears what the talker says"
# Optional: keys of the [Unit] section, as systemd names them. The names of
# `After` join the `After=` line rbm writes: the listener starts after the talker.
unit.After = "talker.service"
```

This demonstrates: where the units go, shared `[default]` settings, `requires` ordering, `options` for capabilities and CPU affinity, `unit.After` for an order of one's own, `stop = "manual"`, `start = "manual"`, `enable = false`, `source_scripts` of a service's own, `ROS_DOMAIN_ID` DDS isolation, `submodules`, and the demo nodes, which need nothing but a `name`, a `command` and a `description`.

### Generated unit structure

`rbm apply` writes one unit per service and brings systemd in line with them:

<img src="docs/screenshots/apply.png" width="949" alt="rbm apply writes the four unit files into /etc/systemd/system, reloads systemd, notes that infantry-chassis is installed but not started, enables soem-bringup for boot and starts it, restarts two whose unit file changed, confirms for two seconds that they stay up, warns that soem-bringup did not stay up, and ends with an error and where its logs are">

For each service, a unit file is generated roughly like this, in `/etc/systemd/system` unless `unit_dir` says otherwise:

```ini
[Unit]
Description=<description>
Requires=<requires ...>               # only when requires is set
After=network-online.target <requires ...>
Wants=network-online.target
<unit.Key=value>                      # each key under `unit`, in the order written

[Service]
Type=simple
User=<user>
Group=<group>                         # the primary group of the account unless one is set
WorkingDirectory=<the directory of the rbm.toml>
Environment=HOME=<home>
Environment=ROS_DOMAIN_ID=42              # each variable of the environment in [default] and of the service
ExecStart=<shell> -lc 'source "<source script>" && ... && exec bash -c "$1"' rbm '<command>'
<options ...>                         # only when options is set
Restart=<restart>
RestartSec=<restart_sec>

[Install]
WantedBy=<wanted_by>

# Managed by rbm from <the rbm.toml it came from>
# Do not edit this file: rbm writes it again at the next `rbm install`.
# To change the service, edit that rbm.toml and run `rbm apply`.
# rbm checksum: <checksum of the rest>
```

The keys a service names under `unit` land in `[Unit]` after the lines of rbm, a `Key=` line each; the names of `After` and `Wants` join the lines of rbm. The last four lines are rbm's own: they say which `rbm.toml` the unit came from and advise to leave the file alone, and the checksum tells a file rbm wrote from one somebody edited by hand. The login shell sources the scripts and hands the last word to a shell of its own, so a command runs as the line that was typed: `ROS_DOMAIN_ID=1 ros2 …`, `cd log && …`, a pipe. One that is a single program takes the place of both shells and becomes the main process of the unit.

The line is written in the dialect of `shell`: `source` as above for Bash and Zsh, `.` for a POSIX shell such as `sh`. Fish has no parameter to hand the command on with, so its unit carries the command inside the line, in single quotes: `ExecStart=fish -lc "source \"<source script>\" && exec bash -c '<command>'"`.

Under launchd each service is a plist, in `/Library/LaunchDaemons` unless `plist_dir` says otherwise, with the same lines of rbm at its end, as a comment that XML passes over:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>listener</string>
    <key>ProgramArguments</key>
    <array>
        <string>/bin/zsh</string>
        <string>-lc</string>
        <string>source "<source script>" && exec bash -c "$1"</string>
        <string>rbm</string>
        <string>ros2 run demo_nodes_cpp listener</string>
    </array>
    <key>WorkingDirectory</key>
    <string><the directory of the rbm.toml></string>
    <key>UserName</key>
    <string><user></string>
    <key>GroupName</key>
    <string><group></string>
    <key>EnvironmentVariables</key>
    <dict>
        <key>HOME</key>
        <string><home></string>
        <key>ROS_DOMAIN_ID</key>
        <string>42</string>
    </dict>
    <key>KeepAlive</key>
    <dict>
        <key>SuccessfulExit</key>
        <false/>
    </dict>
    <key>ThrottleInterval</key>
    <integer>3</integer>
    <key>RunAtLoad</key>
    <true/>
    <key>StandardOutPath</key>
    <string>/Library/Logs/rbm/listener.log</string>
    <key>StandardErrorPath</key>
    <string>/Library/Logs/rbm/listener.log</string>
    <!-- Managed by rbm from <the rbm.toml it came from>
         Do not edit this file: rbm writes it again at the next `rbm install`.
         To change the service, edit that rbm.toml and run `rbm apply`.
         rbm checksum: <checksum of the rest> -->
</dict>
</plist>
```

`restart = "always"` is `<true/>` in place of the dictionary, and `never` writes neither key. What the service prints goes to its log file.

## File tracking and safety

There is no other record of what rbm installed: the last lines of a unit file say which `rbm.toml` it came from, and the checksum tells a file rbm wrote from one somebody edited by hand. Such a file is shown as a diff before it is replaced.

A unit is only written, started or removed on what its `rbm.toml` says, and a file counts only when root, or the user who typed the command, owns it: nobody can put a service in a shared directory and wait for root to run it. The owner is checked before the password is asked for.

### General safety

- Use trusted launch commands only: they run as the account the service names, `root` when it says so.
- `status`, `logs` and `list` change nothing, and `--dry-run` lists what a command would do before it does it.
- Prefer `install` first for brand-new services, and look at the units with `systemctl cat`.

## FAQ

### Foxglove shows topics, but `ros2 topic list` does not

A classic ROS 2 symptom, and the main reason `rbm set` exists. It is almost always a **DDS environment mismatch**:

- The services run with the `ROS_DOMAIN_ID`, `RMW_IMPLEMENTATION` and `ROS_LOCALHOST_ONLY` of the `environment` in `[default]`.
- **Foxglove** reaches the data *through the Foxglove Bridge service*, so it sees whatever the bridge sees, whatever the terminal says.
- An **interactive shell** uses its own DDS settings. Where they differ from the services', `ros2` ends up on another domain than the stack, so the topics look missing.

`rbm set` aligns a shell with the services in one shot: its panel shows the three variables with what the files have, and recommends the domain the nearest `rbm.toml` gives. `rbm set ros2` writes them without the panel:

```bash
rbm set ros2 --domain-id 42     # the domain the services run with
ros2 topic list            # run this in a NEW terminal afterwards
```

Unsure which of the three differs? Compare them by hand, or run `rbm doctor`.

### `rbm set ros2` ran, but `ros2 topic list` is still empty

It writes into startup files, which only **new** shells read. Open a fresh terminal, so that the variables are loaded, or run `rbm doctor`.

### There is no `rbm.toml` here

Run `rbm init` in the workspace to create one, or select one with `--config FILE`, `--user` or `--global`, as the error says. To see whether the machine is ready for one, run `rbm doctor`: with no file it checks the machine alone and says so.

### A service is `MISSING` in `rbm status`

Its unit is not installed: it came into `rbm.toml` after the last `rbm apply`, or was never applied. Run it again, or run `rbm doctor`.

### Does `apply` or `uninstall` touch my *other* projects?

No. Every command works on the nearest `rbm.toml`, and a unit is only written, started or removed on what its own file says. Only a workspace that registers others in `submodules` takes them along. Units whose `rbm.toml` is gone are `rbm prune`'s, and only those.

### How do I run a command across several projects at once?

Register them: `rbm submodule add PATH…` in the workspace above, then run the command there. `rbm status --machine` and `rbm list --machine` show every unit rbm manages on the machine, whichever file declares it.

### How do I keep a service running when I stop the rest?

Set `stop = "manual"` on it. Then `stop`, `disable`, `apply` and `uninstall` all leave it running, so it survives stopping or restarting the rest of the stack. To stop it anyway, name it or pass `--all`. The mirror option `start = "manual"` does the same for starting: useful for on-demand services such as Foxglove.

### Where does rbm store its data?

Nowhere else: each unit file, and each plist, ends with the `rbm.toml` it came from and a checksum of all the lines before, so there is no database to fall out of date. `status --machine` and `list --machine` find the units by those lines.

### Why does `rbm` ask for my password?

A command that changes system services, or the files of the machine, needs root. Typed in a terminal, `rbm apply` runs again through `sudo` with the same arguments, and `sudo` asks for the password right there: on the terminal, or on standard input where that is the only terminal, as under a tool that opens one for the command. With `SUDO_ASKPASS` set, that program asks instead, a terminal or not. `sudo` in front works as always, and from a script, where nobody could answer, the command stops and says to rerun it that way. The password is asked for only once what needs no root is done, so a wrong name is told first. Either way only a file of root, or of the user who typed the command, is run.

The same is asked for a config file, or a shell startup file, that only root may write, for `logs` and `status --long` where this user may not read the journal of the machine, and for `rbm upgrade` of an install under `/usr/local`; joining the group `systemd-journal` spares the journal, which the note before the password says: `sudo usermod -aG systemd-journal $USER`, then a new login. A `--dry-run` changes nothing, so it needs no root, and neither does a command that finds its work done: `prune` with nothing to prune, `install` with every unit file in place already, `apply` with every service as its file wants it, `uninstall` with nothing installed, or `start` with its kind when every service is as asked already.

### Under WSL?

Yes, once systemd is on there, which it is not by default: run `rbm set wsl`, then `wsl --shutdown` in PowerShell and open the shell again. From then on `rbm apply` and the other commands work as on any Linux machine, with the files of the workspace where they are.

### Can the services run on macOS?

Yes, under launchd. `rbm init` writes the file for it there, with `[launchd]` in place of `[systemd]`, and the commands are the same: `rbm apply` puts a plist per service into `/Library/LaunchDaemons`, brings the services up and enables them on boot. What a service prints goes to `/Library/Logs/rbm/<name>.log`, which `rbm logs` follows, as launchd has no journal. A service takes no `options` there, and one that needs capabilities runs as root.

## Development

```bash
cargo build
cargo test                # unit and integration tests
cargo clippy --all-targets -- -D warnings
cargo fmt --all --check
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --document-private-items   # links in the docs
shellcheck scripts/*.sh
```

The integration tests run the installed hooks in the real shells of the machine: bash always, and zsh and fish when they are installed.

`scripts/verify-install.sh <binary>` installs a build into a temporary home as a plain user, checks that a new shell finds `rbm` and completes with it, and uninstalls again. It runs on Linux and macOS and touches nothing outside the temporary directory.

### Layout

A directory is one part of the program, named by what it does: its `mod.rs` lists what is inside and holds what the modules share, and a directory that outgrows a handful of files is split again by role.

```bash
src/
├── main.rs                      # the executable
├── lib.rs
└── cli/
    ├── mod.rs                   # run, and dispatch to a group
    ├── color.rs, shell.rs, style.rs, context.rs, error.rs   # what Cargo's output looks like
    ├── root.rs                  # running as root, and getting there through sudo
    ├── upgrade.rs               # `rbm upgrade`, through the installer of a release, which is built in
    ├── test_support.rs
    ├── args/                    # the command line
    ├── completions/             # the dynamic completion, and `set completion`
    │   ├── mod.rs               # run
    │   ├── engine/              # answers a request
    │   │   ├── matching.rs      # loose matches, ranked
    │   │   ├── scripts.rs       # what the shells load
    │   │   └── values.rs        # the services of the nearest rbm.toml, and what colcon takes
    │   └── install/             # where the files go, and the startup hooks
    │       ├── paths/           # the directories each shell searches
    │       └── startup/         # the block rbm keeps in a startup file
    └── ros/                     # the service commands
        ├── mod.rs               # run
        ├── commands/            # one file per command, and what they share
        │   ├── mod.rs           # dispatch; which file a command works on; the root a command needs
        │   ├── init/            # rbm.toml for a workspace, from what the machine has
        │   ├── add.rs           # the wizard over the packages of a workspace
        │   ├── build.rs         # colcon build for the packages the services run
        │   ├── units.rs         # install, apply, uninstall, prune
        │   ├── lifecycle.rs     # start, stop, restart, enable, disable
        │   ├── status.rs, list.rs
        │   ├── logs/            # rbm logs: a viewer on a terminal, plain lines in a pipe
        │   ├── doctor/          # the health check: checks.rs is one check per function, on values
        │   ├── submodule/       # status, add and remove
        │   └── set/             # the ROS DDS variables, panel/ for the panel of rbm set, build/ for colcon's defaults, wsl.rs for systemd in WSL
        ├── config/              # rbm.toml: what it says, the nearest one, and editing it in place
        ├── deploy/              # the unit files and the plists, and the service manager brought in line with them
        │   ├── mod.rs           # install, apply, uninstall and prune, step by step
        │   ├── manager.rs       # what systemd and launchd have in common, and running their programs
        │   ├── unit.rs          # a service as a unit file
        │   ├── plist.rs         # a service as a plist, for launchd
        │   ├── marker.rs        # the lines at the end of a file that say it is rbm's
        │   ├── registry.rs      # which units on the machine are rbm's
        │   ├── systemd.rs       # the calls to systemctl and journalctl
        │   └── launchd.rs       # the calls to launchctl
        ├── inspect/             # distro.rs, the ROS installations; introspect.rs, the packages
        ├── colcon/              # the build tool of a workspace: its options, its defaults file, the packages in the sources
        └── terminal/            # prompt.rs asks on the terminal, panel.rs is a panel of settings; diff.rs shows what changed
```

Tests sit at the end of the file they test while they are short. Past about 200 lines, or when the module is a directory, they move beside the code as `tests.rs` next to its `mod.rs`. The integration tests under `tests/` are one file per subject, with what they share in `tests/support/`.

| Path                            | Purpose                                                      |
| ------------------------------- | ------------------------------------------------------------ |
| `scripts/install.sh`            | Installer for Linux and macOS                                |
| `scripts/release-stage.sh`      | Builds one platform into `dist/`                             |
| `scripts/release-package.sh`    | Builds the distribution packages from `dist/`                |
| `scripts/homebrew-formula.sh`   | Brings `Formula/rbm.rb` to a release from its `SHA256SUMS`   |
| `scripts/release-repo.sh`       | Builds the apt and dnf repositories of a release for Pages   |
| `scripts/aur-update.sh`         | Brings the AUR package files to a release                    |
| `scripts/verify-install.sh`     | Installs a build as a user and completes in real shells      |
| `scripts/verify-packages.sh`    | Installs and checks a release inside a container             |
| `scripts/verify-completion.sh`  | Presses Tab in bash, zsh and fish and checks the result      |
| `scripts/verify-in-docker.sh`   | Runs the above on one distribution                           |
| `scripts/screenshots.py`        | Draws the terminal images of this file from what rbm prints  |
| `packaging/nfpm.yaml`           | Package metadata for deb, rpm, apk and Arch Linux            |
| `packaging/aur/PKGBUILD`        | The AUR package: the Arch package of a release, as it is     |

### Adding a command

Add a variant to `Commands` in `src/cli/args/mod.rs` and a branch to the dispatch in `src/cli/ros/commands/mod.rs`, then write the command in a file of its own under `src/cli/ros/commands/`, or beside it in `src/cli/` where it is about rbm itself rather than about a workspace, as `upgrade` is. A command reads its arguments and reports; what it does belongs next to what the others do, in `config/`, `deploy/`, `inspect/` or `terminal/`. Use the `Shell` for output: status and diagnostics go to stderr, results go to stdout. Report progress with `status`, remarks with `note`, and failures through `CliError`, which takes a `help` line whenever there is something to do instead. `Scope` goes on every command that works on a file, and `Switches` on the ones that ask or change something, so that each help page lists only what the command takes.

Dynamic values, such as service names read from the workspace configuration, are completed by attaching a custom completer to the argument:

```rust
use clap_complete::engine::{ArgValueCompleter, CompletionCandidate};

fn complete_services(current: &std::ffi::OsStr) -> Vec<CompletionCandidate> {
    let current = current.to_string_lossy();
    ["chassis", "vision-autoaim", "foxglove-bridge"]
        .into_iter()
        .filter(|name| name.starts_with(current.as_ref()))
        .map(CompletionCandidate::new)
        .collect()
}

#[arg(add = ArgValueCompleter::new(complete_services))]
service: String,
```

The same snippet is kept as a compiled doctest in `src/cli/completions/mod.rs`.

### Release

Push a tag, or run the **Release** workflow with a version such as `0.1.0`. The workflow bumps `Cargo.toml` and `Cargo.lock`, commits the bump to the branch it ran on, tags `v0.1.0`, and publishes:

1. Builds `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` on x86_64 machines, the second cross-built and started under qemu, and `aarch64-apple-darwin` and `x86_64-apple-darwin` cross-built on Linux, their Mach-O headers checked, each with its `install.sh` tarball; runs the installer on the x86_64 machine
1. Packages `.deb`, `.rpm`, `.apk` and Arch Linux archives
1. Publishes the GitHub Release with `SHA256SUMS`

Once the release is published, the **Homebrew** workflow brings `Formula/rbm.rb` to it, and the **Repository** workflow publishes its apt and dnf repositories on GitHub Pages; a pre-release goes to neither.

A release stops before publishing if any check fails, and rerunning a failed release resumes it.

Every push to `develop` that changes more than documentation runs the **Beta** workflow, which builds and packages that commit for Linux as above and publishes the result as a pre-release under `v0.1.0-beta.<run number>`, with the version of `Cargo.toml`: `install.sh --version v0.1.0-beta.12` installs one, and `rbm upgrade --beta` brings the latest.

The packages and the installer are checked in a container by hand:

```bash
scripts/release-stage.sh x86_64-unknown-linux-musl linux-x64
scripts/release-package.sh                      # needs nfpm on PATH
scripts/verify-in-docker.sh ubuntu              # also: ubuntu22 debian fedora rocky arch opensuse alpine
```

The terminal images of this file are drawn by `scripts/screenshots.py`, from rbm running in a container with a stand-in for `systemctl`; run it when what rbm prints changes.

## Contributing

Contributions are welcome! Please open issues or submit pull requests for bug fixes, improvements, or new features; [Development](#development) says how the source is laid out and checked.

Licensed under the **Apache License 2.0** — see [LICENSE](./LICENSE).

## Acknowledgements

`rbm` is the second generation of [ROS2 Systemd Manager](https://github.com/hnrobert/ros2-systemd-manager), which does the same with Python and a generated Makefile. It keeps what made the first one work: one declarative file per workspace that becomes ordinary systemd units, the `init`, `add` and `set` commands, one table with the defaults of every service, on-demand and keep-running services, and a unit layout that `systemctl` explains on its own.

Coming from ROS2 Systemd Manager, [the migration guide](docs/migrations/20261224-ros2-systemd-manager.md) goes over every command and every key; in short:

| ROS2 Systemd Manager                                  | rbm                                                                  |
| ----------------------------------------------------- | -------------------------------------------------------------------- |
| `ros2_services.yaml`                                  | `rbm.toml`                                                           |
| `ros2-systemd-manager init`, `add`, `set`             | `rbm init`, `rbm add`, `rbm set ros2`                                |
| `set --completion on`, `completion bash`              | `rbm set completion install`, `rbm set completion generate bash`     |
| `make install`, `apply`, `update`, `uninstall`        | `rbm install`, `apply`, `uninstall`                                  |
| `make start`, `stop`, `restart`, `enable`, `disable`  | `rbm start`, `stop`, `restart`, `enable`, `disable`                  |
| `make status`, `logs`, `list`                         | `rbm status`, `rbm logs`, `rbm list`                                 |
| `list --global`                                       | `rbm list --machine`                                                 |
| `-g`, `--global`: every config ever installed         | `submodules`: one command covers a workspace and those it registers  |
| `workspaces.<key>`, chosen with `-w KEY`              | one `rbm.toml` per workspace                                         |
| `depends_on`                                          | `requires`                                                           |
| `service_options`                                     | `options`                                                            |
| `explicit_start: true`                                | `start = "manual"`                                                   |
| `explicit_stop: true`                                 | `stop = "manual"`                                                    |
| `use_root: true`                                      | `user = "root"` on the service                                       |
| `setup_script`, `setup_scripts`                       | `source_scripts`, a list                                             |
| `ros_domain_id` of a workspace                        | `ROS_DOMAIN_ID` in the `environment` of `[default]`                  |
| `makefile`, and the generated `Makefile`              | none: the commands complete by themselves                            |

Built on [clap](https://github.com/clap-rs/clap) and `clap_complete`, for the command line and its dynamic completion; `anstyle`, for the palette taken from Cargo; `toml_edit`, for changing `rbm.toml` in place with its comments; and `serde`, `crossterm`, `uzers`, `time`, `indexmap`, `shlex` and `unicode-width`.
