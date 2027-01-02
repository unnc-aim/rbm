# rbm

[![CI](https://github.com/unnc-aim/rbm/actions/workflows/ci.yml/badge.svg)](https://github.com/unnc-aim/rbm/actions/workflows/ci.yml) [![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue)](./LICENSE)

Boot Manager for ROS projects.

`rbm` turns what a ROS workspace declares in one `rbm.toml` into services of the machine: systemd units on Linux and launchd daemons on macOS. They start on boot and come back after a failure, each after the ones it needs. `apply` brings the service manager in line with the file and removes only what the file owned. A single binary writes them and ships its own dynamic shell completion: on every Tab the installed script asks `rbm` for the candidates, so services, commands and options complete without regenerating any file. A service can say what makes it healthy, such as a line in its log, a topic that is publishing or a port that answers. `apply` waits for it, and `status` and `doctor` report whether it is.

---

<picture>
   <source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/overview-dark.png">
   <img src="docs/diagrams/overview.png" width="960" alt="rbm.toml declares the services; rbm apply writes their unit files or plists and systemd or launchd runs them from boot; rbm init and rbm add write the file, and rbm status, logs and doctor read what the services are doing. Below, a terminal: rbm apply asks for the password and writes the unit files, and rbm status lists the services.">
</picture>

`rbm.toml` is the only record of what runs. Every command works on the nearest one, `apply` turns it into ordinary unit files that `systemctl` explains on their own, and `status`, `logs` and `doctor` read back what the machine says.

## Highlights

- **One file integrating multiple services** — one `[[services]]` table per service, with its dependencies, its own user and, under systemd, settings for the `[Service]` section, all declarative.
- **A command for each step** — `init` writes the file filled in from the machine, `add` fills it in from the packages of the workspace, `build` builds the package a service runs, `apply` deploys it, and `set` aligns the DDS environment of the shells with the services and sets the defaults of `colcon build`.
- **Reconciling instead of replacing** — `apply` restarts a service whose unit file changed, takes down what the file no longer has and leaves the rest running; a unit edited by hand is shown as a diff before it is replaced.
- **Healthy, not just up** — a service says what makes it healthy in its `healthcheck`: a line in its log, a topic that is publishing, a port that answers. `apply` waits for it, and `status` and `doctor` report it.
- **Multi-project friendly** — one `rbm.toml` per workspace, and `submodules` let one command cover a workspace and those below it.
- **Safe by default** — a checksum in every unit, `--dry-run` on the commands that deploy, and, as root, only a file owned by root or by the user who asked for root is run.
- **Nothing hidden** — ordinary systemd unit files and launchd plists, which `systemctl status` and `launchctl print` explain like any other service.

## Why `rbm`

A robot has the same few needs whoever starts its nodes: they come up at boot, a node that dies comes back, each starts after the ones it needs, and someone can tell whether it is ready. These are the usual ways to meet them, and what each leaves to you:

| Way                                                   | What it gives                                                                                                                                                               | What it leaves to you                                                                                                                                                                                           |
| ----------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| systemd units by hand                                 | Everything systemd has: start at boot, restart, order, the journal, and `systemctl status` for every node                                                                   | Every unit is written and kept by hand: a shell line that sources the ROS setup files, the account and its environment, and a copy for each robot. Nothing builds the workspace or says whether a node is ready |
| `ros2 launch` with `respawn`                          | One launch file starts many nodes, and `respawn` starts one again that dies                                                                                                 | Only while the launch runs: nothing starts it at boot, keeps it after a logout, or orders it after a node of another launch file                                                                                |
| A boot script, as `rc.local` or an `@reboot` cron job | Everything starts once the machine is up, in the shell the team already uses                                                                                                | A node that dies stays down until the next boot, and its output goes wherever the script sends it                                                                                                               |
| A process supervisor, as supervisord                  | Starts programs at boot and restarts them, with a command line and a log for each                                                                                           | It runs beside systemd and knows nothing of ROS: the setup files and the workspace are a wrapper script per program                                                                                             |
| `robot_upstart`                                       | `rosrun robot_upstart install` installs a launch file as a job that starts at boot                                                                                          | ROS 1 only, one job per launch file, and nothing of the workspace: the packages have to be built and installed first                                                                                            |
| Containers (Docker, Podman)                           | The same image on every robot, with ROS and the workspace inside, started at boot by the container runtime                                                                  | An image to build and keep for each architecture, and devices such as a USB port, a CAN bus or an EtherCAT bus to pass in by hand                                                                               |
| `rbm`                                                 | The units of the first row, written from the `rbm.toml` in the workspace: `source_scripts`, `requires`, a `healthcheck` and `rbm build`, on every machine that has the file | systemd on Linux or launchd on macOS: in a container without systemd, or on WSL before `rbm set wsl`, it says so and writes nothing                                                                             |

Where a launch file in a terminal is enough, it is the shorter way. `rbm` is for the robot whose nodes have to come up at boot, stay up, and say when one of them is not ready.

## Table of contents

- [Highlights](#highlights)
- [Why `rbm`](#why-rbm)
- [Table of contents](#table-of-contents)
- [Quick start](#quick-start)
- [Installation](#installation)
- [The file](#the-file)
   - [Scoping: the nearest `rbm.toml`](#scoping-the-nearest-rbmtoml)
   - [Submodules](#submodules)
- [Init](#init)
- [Adding services interactively (`rbm add`)](#adding-services-interactively-rbm-add)
- [Building (`rbm build`)](#building-rbm-build)
- [Deploying (`rbm apply`)](#deploying-rbm-apply)
- [Health checks](#health-checks)
- [Watching the services](#watching-the-services)
   - [`rbm status`](#rbm-status)
   - [Logs (`rbm logs`)](#logs-rbm-logs)
   - [Health check (`rbm doctor`)](#health-check-rbm-doctor)
- [Setting up the shell (`rbm set`)](#setting-up-the-shell-rbm-set)
- [ROS DDS environment (`rbm set ros2`)](#ros-dds-environment-rbm-set-ros2)
- [Defaults for `colcon build` (`rbm set colcon`)](#defaults-for-colcon-build-rbm-set-colcon)
- [The configuration of `catkin build` (`rbm set catkin`)](#the-configuration-of-catkin-build-rbm-set-catkin)
- [WSL (`rbm set wsl`)](#wsl-rbm-set-wsl)
- [CLI](#cli)
   - [Action reference](#action-reference)
   - [Exit codes](#exit-codes)
   - [Shell completion](#shell-completion)
- [FAQ](#faq)
- [Development](#development)
- [Contributing](#contributing)
- [Acknowledgements](#acknowledgements)

What a file can say is in [its reference](docs/configuration.md), and how rbm works inside is in [ARCHITECTURE.md](ARCHITECTURE.md).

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
rbm apply --build demo-talker   # changed a package? build the one a service runs, and restart it
```

<img src="docs/screenshots/status.png" width="1702" alt="rbm status lists the six services of the example configuration: three active, with how long each has been up; one failed, with how its last run ended and where its logs are; one that starts only when named; and one that is not installed yet, with what to run">

That's it. The services now survive reboots and restart themselves on failure.

## Installation

> **Note:** The Linux binaries are static, so no particular glibc version is required. On macOS the services run under launchd.

### Install script

```bash
curl -fsSL https://raw.githubusercontent.com/unnc-aim/rbm/main/scripts/install.sh | bash
```

The installer shows its plan and asks once. By default it installs rbm for all users under `/usr/local`, through sudo where the script does not run as root. Where sudo needs a password, it is asked for once the plan is agreed to; where no password comes, or a wrong one three times, the installer offers to install for the current user under `~/.local` instead, and `--user` installs there from the start, without root. The installer downloads the latest release for the current platform, with a progress bar on a terminal, checks it against `SHA256SUMS`, and installs the binary with its shell completions and the startup-file hooks they need. It is safe to rerun: where rbm is installed already, the plan says which version replaces which. The same command works on Linux, on macOS with Apple Silicon and on macOS with Intel.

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

`--shell` may be repeated; by default every installed shell is configured. With `--yes` nothing is asked: where sudo has no password, the installer stops and names `--user`. `RBM_RELEASES_URL` names the index of releases the installer downloads from, GitHub by default; where GitHub is out of reach, set it to an index that mirrors the releases, as in `RBM_RELEASES_URL=https://mirrors.example.org/rbm`.

On macOS the script runs with the bash 3.2 that ships with the system, and it installs for zsh, the default login shell, without any extra setup.

<picture>
   <source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/install-dark.png">
   <img src="docs/diagrams/install.png" width="960" alt="The installer downloads the release and checks SHA256SUMS, shows its plan and asks once whether to proceed; with --user it installs under ~/.local/bin, for all users it needs root or a password for sudo, and where no password comes it offers the current user instead. Below, a terminal: the installer downloads the release, shows its plan, asks once and says what it installed.">
</picture>

### Distribution packages

Every release ships `.deb`, `.rpm`, `.apk` and Arch Linux packages for `x86_64` and `aarch64`. They install `rbm` to `/usr/bin`, with the completion files at the conventional paths of that distribution, and each is named after the tarball of its platform: `rbm-v<version>-linux-x64.deb`.

```bash
sudo apt install ./rbm-v0.1.0-linux-x64.deb
```

The same packages are in an apt repository and a dnf repository at `https://unnc-aim.github.io/rbm/`, signed with one key, so the package manager checks every package and `apt upgrade` and `dnf upgrade` bring the next release. The key is imported once, from the same address:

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

The package leaves the completion files to `rbm` itself: `rbm set completion install` puts them where the shells of this user look. `brew upgrade` brings the next release.

On Arch Linux the package is in the AUR, built from the release's own Arch package:

```bash
paru -S rbm
```

`paru` stands for the AUR helper of your choice; `pacman -U rbm-v<version>-linux-x64.pkg.tar.zst` installs the same package from a release by hand.

### Upgrade

`rbm upgrade` brings an install made by `install.sh` to the latest release. It finds where the running rbm was installed, `/usr/local` or `~/.local`, downloads the release for the platform, checks it against `SHA256SUMS` and replaces the binary; the completion files ask `rbm` itself for what to offer, so they are left as they are. For all users the password is asked for, as by the other commands. With the latest release in place already, nothing is downloaded and no password is asked for; `--dry-run` says what would happen.

```bash
rbm upgrade              # the latest release
rbm upgrade --beta       # the latest beta
rbm upgrade --release    # the latest release again, whatever runs
```

`--beta` takes the latest pre-release of the index, the `v0.1.0-beta.12` that the Beta workflow publishes, whatever runs; `--release` takes the latest release, also where a plain upgrade would say that a newer rbm runs. `--releases URL` names another index, as `RBM_RELEASES_URL` does for the installer: the latest release is where its `latest` leads, and the latest beta is the first pre-release of its `releases.atom` feed. Packages are upgraded by the package manager.

### Compatibility

| System                                      | `x86_64`  | `aarch64`  | How it is checked                                                                                   |
| ------------------------------------------- | --------- | ---------- | --------------------------------------------------------------------------------------------------- |
| Ubuntu 22.04, Ubuntu 24.04, Debian 12       | Yes       | Yes        | Package and installer checked in a container by hand, `scripts/verify-in-docker.sh`                 |
| Fedora 41, Rocky Linux 9, openSUSE Leap 15  | Yes       | Yes        | Package and installer checked in a container by hand, `scripts/verify-in-docker.sh`                 |
| Arch Linux, Alpine 3.21                     | Yes       | Yes        | Package and installer checked in a container by hand, `scripts/verify-in-docker.sh`                 |
| macOS 11 and later                          | Yes       | Yes        | Cross-built on Linux, Mach-O header checked per release; services with a stand-in for `launchctl`   |
| WSL 2                                       | Yes       | Yes        | The same binary as Linux: systemd turned on by `rbm set wsl`; not run on a real WSL                 |

The Linux binaries are static, so no particular glibc version is required. The services need systemd as the first process: under WSL turn it on with `rbm set wsl`, and in a container start the container with systemd as PID 1; where systemd does not run, `rbm` says so and writes nothing. On macOS the services run under launchd, with the same commands; see [Can the services run on macOS?](#can-the-services-run-on-macos) and [Under WSL?](#under-wsl).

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

## The file

A workspace is one `rbm.toml`: one `[[services]]` table per service, and `[default]` for what they share. `rbm init` writes it filled in from the machine and `rbm add` from the packages of the workspace. The two demo nodes of ROS 2 are as short as it gets:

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

| Key               | Default        | What it says                                                                          |
| ----------------- | -------------- | ------------------------------------------------------------------------------------- |
| `name`, `command` | needed         | The service is `<name>.service`, and runs `command` once `source_scripts` are sourced |
| `requires`        | `[]`           | Services of the same file that must be up first                                       |
| `start`           | `auto`         | `manual`: started only when named, and not on boot                                    |
| `stop`            | `auto`         | `manual`: kept running by `apply`, `stop` and `uninstall` unless named                |
| `enable`          | `true`         | Whether to start on boot                                                              |
| `environment`     | of `[default]` | Variables on top of those of `[default]`, as `{ KEY = "value" }`                      |
| `healthcheck`     | none           | What makes the service healthy: [Health checks](#health-checks)                       |

The [example configuration](docs/configuration.md#example-toml-configuration) shows a file with everything in use, and the reference explains every key: `options` and `unit` for systemd, `submodules`, `[systemd]` or `[launchd]`, and `[apply]`.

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
- The path may be as deep as it needs to be: `src/driver_ws` is a workspace two directories down, and what it registers in turn is followed as well.
- From inside one of them, the same command acts on that workspace alone, and on what it registers.
- Either way, a service of any of them can be named: `rbm restart driver-node` works from both directories.
- `rbm status` and `rbm list` show the workspace's own services first, then the rest of the family after a divider, those of the files above included, registered or not.
- A registered directory that is not there, or whose `rbm.toml` cannot be read, only gets a warning: the command goes on with the workspaces that are.
- `rbm init` inside a workspace asks whether to register the new file in the one above; `--force` answers yes.

<picture>
   <source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/scopes-dark.png">
   <img src="docs/diagrams/scopes.png" width="960" alt="Tree diagram of the example configuration: robot_ws/rbm.toml registers perception and src/driver_ws, which registers hw_ws in turn; a command works on the nearest file and what it registers, and a service of any of them can be named. Below, a terminal in hw_ws: rbm list shows its own service first and the rest of the family after, and rbm restart driver-node asks for the password.">
</picture>

`rbm submodule` lists what is registered, one line per directory, in the way of `git submodule`. Without a subcommand, or with `status [PATH…]`, it prints one line for every registered directory, as `git submodule status` does, and what a registered workspace registers in turn follows below it. A path keeps the lines of what it names, and those on the way down to it. With `--json` the same tree comes as one JSON document on stdout, each directory with its state and its services, for a tool to read.

<img src="docs/screenshots/submodule.png" width="988" alt="rbm submodule prints a tree: perception with its services vision and detection, the driver workspace it registers in turn, a registered directory that has no rbm.toml, and one whose file cannot be read, with the reason">

- A space marks a workspace, `-` a directory without an `rbm.toml`, and `!` one whose file cannot be read; in brackets are the services of its own file.
- `add PATH…` registers a directory below the workspace that has an `rbm.toml`, named by its path from here. The entry goes into the file of the workspace that registers it, comments and all. A directory without a file gets one, as `rbm init` writes it, when agreed to. With nothing named, the directories below that have a file and are not registered yet are offered, to tick any number of them.
- `remove PATH…` takes directories out of the list again. Nothing is uninstalled: `rbm uninstall` in their directories does that.

## Init

Run in the root of your ROS workspace:

```bash
cd ~/robot_ws
rbm init
```

<img src="docs/screenshots/init.png" width="702" alt="rbm init writes rbm.toml and notes that rbm add adds services, which rbm apply then starts">

It writes:

- `./rbm.toml` says how the services run; nothing runs yet. It is laid out like the file ROS2 Systemd Manager scaffolds: notes on what a service can say and on the commands, a commented example of each kind of service, and `[default]` filled in from the ROS installation under `/opt/ros` and the `ROS_DOMAIN_ID` the shell has. More variables and settings that robots often set are commented in, ready to be taken in by removing the `#` in front. The file names no account and no shell: the services run as whoever deploys them, in that user's group, home and login shell. A service is added by `rbm add`, or by filling in an example. On macOS the file is for launchd, with `[launchd]` in place of `[systemd]`.

For a workspace whose services `rbm add` will write, `rbm init --minimal` gives a short file instead: the commands, one commented service with every key and the same sections, without the notes and the four examples.

To see rbm run before there is a workspace, `rbm init --demo` writes a file whose two services are the demo nodes of ROS 2, `talker` and `listener`, and nothing else. It follows the rules of `rbm init`, so an existing `rbm.toml` is only written again with `--force`, and the ROS it finds must have the package: where `demo_nodes_py` is not installed, as on a `ros-base` install, it stops and names the package to install, `sudo apt install ros-<distro>-demo-nodes-py`. The file is the one in [The file](#the-file), with a comment on each part.

The ROS installation is the one the shell has already sourced, or the only one installed. ROS 2 and ROS 1 are found the same way, since all a workspace needs from either is its `setup.bash`; what follows differs. A ROS 2 workspace is built by colcon into `install`, a ROS 1 one by catkin into `devel`, and ROS 1 needs a master before anything else runs, so its examples start with a commented `roscore` service.

An existing `rbm.toml` is only written again with `--force`. `--user` and `--global` write `~/rbm.toml` and `/etc/rbm/rbm.toml`, the latter as root. Inside a workspace, `rbm init` asks whether to register the new file in the one above. The [example configuration](docs/configuration.md#example-toml-configuration) shows the examples filled in, with two demo nodes more.

## Adding services interactively (`rbm add`)

Instead of writing service entries by hand, run the wizard: it looks through the ROS command line into the packages that the source scripts bring in, and writes the entries for you, around the comments already there.

```bash
rbm add                             # pick packages interactively
rbm add demo_nodes_py               # add one package (path or name)
rbm add --all-packages              # add every package in the workspace
rbm add --external foxglove_bridge  # add a package that came with ROS
rbm add --apply demo_nodes_py         # add one package, then deploy the workspace
```

<picture>
   <source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/add-dark.png">
   <img src="docs/diagrams/add.png" width="960" alt="Steps diagram of the rbm add wizard: choose packages, choose how to run each one, give arguments, name and describe, resolve conflicts, then preview and write; every question offers all defaults for the package or for all that follow. Below, a terminal: the wizard's first question, the packages to tick.">
</picture>

The flow:

1. **Choose packages** — with no `TARGET`, the packages installed under the workspace are offered, to tick any number of them: only those with a launch file or an executable, since the wizard could do nothing with the others. With `--external`, what the source scripts bring in from outside follows after them, the packages that came with ROS first of all. Typing narrows the list down, the arrows, PgUp and PgDn move in it, space ticks, and the title says which part of a long list is on the terminal. A package name, or a path inside the workspace, selects the package it belongs to; `--all-packages` takes every one that is offered. Tab completes the same names, `--external` included.
1. **Choose how to run each package** — the questions of a package start here, with nothing asked before them: any number of its launch files and of the executables that `ros2 run` would find, with space to tick and a service for each. The first way is ticked from the start, so Enter alone runs the package as it is; a package with nothing ticked is skipped.
1. **Arguments** — for a launch file, every argument is asked for with its default offered and becomes `name:=value`. For an executable on ROS 2, parameters are typed as `key:=value`, one per line, and a parameter file of the package can be picked as `--params-file`.
1. **Name and describe** — each service is named after its package, with hyphens: `demo_nodes_py` becomes `demo-nodes-py`, with the executable appended for an executable, and with the launch file appended when the package has more than one, since they would all be named the same. The description defaults to the package, with the executable or the launch file after it. A name that another service of the same run already has is asked for again.
1. **Conflicts** — for a name that is in the file already: overwrite it, overwrite it and the ones that follow, skip it, or skip it and the ones that follow.
1. **Preview and write** — the services are listed with their commands, and the last question names the file they go to, by its path. Where other configs that this user may write are there, the files of the workspaces above, the one in the home directory and the one of the whole machine, the file is chosen there instead; a service written to another of them takes the source scripts it was found through, of its own. With `--config`, `--user`, `--global` or `--yes`, it is the file named, or the workspace's own. With `--apply`, `rbm apply` runs afterwards on the file they went to, which needs root: the password is asked for before the first question, so that the wizard does not have to start over. The same goes for an `rbm.toml` that only root may write.

Each question of a package that has a default has two choices under it, `all defaults of this package` and `all defaults, this package and all that follow`: how to run it, an argument of a launch file that has a default, a parameter, the parameter file, the name and the description of a service. Either one ends the questions from there: the package runs its first way to run, passes no parameter and no parameter file, takes the name and the description it would be given anyway, and leaves every launch argument to the launch file. An argument without a default is asked for all the same. In the list of ways to run, the two are rows to tick beside the ways, and one of them ticked wins over whatever else is ticked. The second choice holds for every package that follows, so a long list needs one answer; the last package is not offered it. Without a terminal, a choice is taken by typing its words. A default stands dim where the answer goes, and what is left of it after what is typed does too, as a shell suggests: Enter takes it, Tab or → takes the rest as typed, and from there the line is edited as in a shell, ← and → moving through it, a word at a time with Ctrl.

Esc or Ctrl+C cancels a question of the wizard, and with it the wizard: nothing is written, and rbm exits with `130`. A yes/no question that is cancelled takes no answer at all; one that nobody is there to answer takes its default.

A tool with an interface of its own, such as an editor, stands in for the person at the terminal. `rbm add --list` prints what the wizard would offer as one JSON document on stdout: every package with its launch files and executables, the arguments of each launch file with its default, the name and the description its service would be given, and whether the workspace is built. For a package that is named, what the wizard would ask is said on the command line instead, and with `--yes` (`-y`) nothing is asked at all:

```bash
rbm add --list                                   # what could be added, as JSON
rbm add demo_nodes_py --launch talker.launch.py --argument period:=2 --yes
rbm add demo_nodes_py --run talker --param rate:=10 --params-file demo_params.yaml --name talker-node --yes
rbm add --all-packages --yes                     # every package, each its first way and its defaults
```

Under `--yes` the service takes the first way to run it unless `--launch` or `--run` names one; every launch argument is left to the launch file unless `--argument NAME:=VALUE` gives it; no parameter is passed unless `--param KEY:=VALUE` or `--params-file` gives one, the file being one of the package's; and the name and the description are the ones the wizard would work out unless `--name` or `--description` says another. What has no default is refused, as a launch argument without one is, with the file as it was; so is a service of that name that is in the file already, unless `--replace` says to overwrite it or `--name` gives another. With `--all-packages`, a service that is in the file already is passed over with a note. Without `--yes`, what the command line says stands in for its question and the wizard asks the rest.

The packages of the workspace come first; anything from outside it is offered only with `--external`, after them. A workspace that was never built has no `install/setup.bash` yet: the wizard looks past the missing script, with a warning, into the ones that are there, so `rbm add --external` works before the first `colcon build`. A workspace with sources and none of them installed is not built: the wizard asks whether to run `rbm build` now, yes by default, and goes on with what that installs; where nobody could answer, or under `--yes`, it stops with `error: the workspace is not built` and says to run `rbm build`, then `rbm add`. A service for a package from outside the workspace is written with `source_scripts` of its own, so that it does not depend on the workspace being built, as the [example configuration](docs/configuration.md#example-toml-configuration) does by hand.

An entry the wizard generates:

```toml
[[services]]
name = "foxglove-bridge"
command = "ros2 launch foxglove_bridge foxglove_bridge_launch.xml port:=8765"
description = "foxglove_bridge"
source_scripts = ["/opt/ros/jazzy/setup.bash"]
```

## Building (`rbm build`)

`colcon build` and `catkin build` build a whole workspace, and take a package by its name in the directory of the workspace. What is usually wanted is one package, the one a service runs: `rbm build` finds it from the service's command and builds it where the service runs, with `colcon build`, or with `catkin build` in a workspace that catkin_tools initialized.

```bash
rbm build                           # every package, of this workspace and of those it registers
rbm build demo-talker               # the package the service runs: --packages-select for colcon, --no-deps for catkin
rbm build soem-bringup chassis      # as many as named, one build per directory
rbm build chassis -- --symlink-install   # what follows `--` goes to the build tool as it is
rbm build --dry-run chassis         # lists the commands and builds nothing
rbm build chassis --stop            # stops what runs the packages first, without asking; --no-stop builds as they run
```

To build and deploy in one go, `rbm apply --build` builds first and then restarts what was built where it runs, `rbm install --build` builds and puts the unit files in place, and `rbm start --build` and `rbm restart --build` build what the services run before they act; see [Deploying](#deploying-rbm-apply). A build replaces a package under the services that run it, so what runs the packages of the build is stopped first: every service of the tree that does is found at the start, and those that are active are asked of once whether to stop all of them, some of them, which is asked and confirmed once more, or none. What was stopped is started again after the build, and left down where the build fails. `--stop` stops them all and `--no-stop` none, without a question, and `--stop=SERVICE,…` names those to stop; where there is no terminal to ask on, as from a script, they are left running and said. `restart --build` asks nothing, as it stops what was named anyway: it stops them before the build and starts them after it.

A service is named as everywhere else, by its unit or without the suffix, and Tab completes the names. The package is read from the command, as `ros2 launch PKG …`, `ros2 run PKG …`, `rosrun PKG …` and `roslaunch PKG …` name it, and must be in the sources of the workspace. A service that runs a package which came with ROS, as `foxglove_bridge` does, has nothing to build here and is refused by name, where colcon would only warn that it knows nothing of the package; with `--build` it is left out with a note instead, as the command goes on to the service. A service runs where its `rbm.toml` is, and so does its build: the services of a file share one. Everything is settled before anything runs.

The build runs in the environment of this shell, with the source scripts of the file sourced first, as a service sources them, except for those inside the workspace, which are what the build is about to make. A script from outside that is not there is warned of and left out. What the tool prints is shown as it comes, and its exit status is rbm's: a build that fails stops there. For colcon, `--packages-select` after `--` is refused beside named services, since colcon takes the last one it is given and the services would be left out.

Which tool builds a workspace follows the workspace itself. One that catkin_tools initialized keeps a `.catkin_tools` directory in its root, as `catkin config`, `catkin build` and [`rbm set catkin`](#the-configuration-of-catkin-build-rbm-set-catkin) leave it, and is built with `catkin build`; every other workspace is built with `colcon build`, which keeps nothing of the kind. Each directory is told apart on its own, so a colcon workspace inside a catkin tree is built with colcon.

Without a service, every workspace of the tree is built whole: this one first, then the ones it registers. That is the build `rbm add` offers for a workspace that is not built yet. After the `--`, Tab offers the options of the build tool that rbm knows, each with what it does, and an option that takes packages offers the packages of the workspace. `RBM_COLCON` and `RBM_CATKIN` name other programs to run in place of colcon and of catkin, for tests.

What [`rbm set colcon`](#defaults-for-colcon-build-rbm-set-colcon) and [`rbm set catkin`](#the-configuration-of-catkin-build-rbm-set-catkin) wrote applies as well: it is used by `rbm build` and by a plain `colcon build` or `catkin build` alike, and what follows `--` wins over it.

## Deploying (`rbm apply`)

`apply` brings the machine in line with the file: the unit files are written, the services are started and enabled on boot, and nothing else is touched. It needs root, and asks for the password itself.

<picture>
   <source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/apply-dark.png">
   <img src="docs/diagrams/apply.png" width="960" alt="Flowchart of rbm apply: what the file no longer defines is taken down; a service whose unit file changed gets it again and is restarted, one not active and enabled as wanted is started; rbm waits until each is up and healthy, and exits with 0 or 101. Below, a terminal: sudo's question, the unit files written, and a service that did not stay up, said with an error.">
</picture>

- What the file no longer defines is taken down first, and only units this file owns.
- A service whose unit file changed gets it again and is restarted where it runs; a unit edited by hand is shown as a diff before it is replaced.
- With `--build` (`-b`), what the services run is built first, as [`rbm build`](#building-rbm-build) builds it, as this user and before the password is asked for; what runs the packages of the build is stopped before it, as [`rbm build` asks of it](#building-rbm-build), and started again after the build. Every service of the build that still runs is restarted, as what it runs is new. Without a service named, those are the services of the group `restart` takes. A build that fails stops the command with the build tool's exit status; nothing is deployed, and what was stopped stays down.
- A service that is active, and enabled, as its file wants already is left alone and counted as running already.
- A service with `start = "manual"` is installed but not started, unless it is named; one with `enable = false` is started but not enabled.
- What was started is waited for, `confirm_sec` of `[apply]`, two seconds by default; and where a service says what makes it [healthy](#health-checks), until it is, at most `start_period + retries × interval` from the moment it was brought up. One that did not stay up, or did not become healthy, is reported with how it ended or why its check fails, `rbm apply` exits with `101`, and the help names `rbm logs`. `--wait SEC` caps both waits.

`rbm install` writes the unit files and reloads systemd without starting anything, so that they can be inspected with `systemctl cat` first; with `--build` it builds first as well, and starts nothing all the same but what the build stopped. `rbm start --build` and `rbm restart --build` build first as well: `restart` asks nothing about stopping, as it stops what was named anyway, and stops them before the build and starts them after it; `start` starts what is down and brings up again what it built and finds running already, as what it runs is new; a service with nothing to build is started or restarted as it is. `--dry-run` lists what would be done, and needs no root. The order of the steps is in [ARCHITECTURE.md](ARCHITECTURE.md#apply-step-by-step).

## Health checks

A service that is up is not always ready: a driver node is active long before its bus is connected. A service says what makes it healthy in its `healthcheck`, and rbm waits for it and reports it.

```toml
[[services]]
name = "soem-bringup"
command = "ros2 launch soem_bringup bringup.launch.py"
healthcheck.test = ["LOG", "EtherCAT connected"]   # a line of the log since the service was started
healthcheck.start_period = "30s"                   # a failed check this long after a start does not count
```

`healthcheck` has `test`, `interval`, `timeout`, `retries` and `start_period`, with a duration as `30s`, `5m` or `1m30s`. The `test` is one command as a list: the first word names it and the rest are its arguments. `CMD` and `CMD-SHELL` run a program, or one line of shell where several are joined; the commands of rbm's own look at what the machine says: `LOG`, `PORT`, `URL`, and `ROS1-` or `ROS2-` before `NODE`, `TOPIC`, `SERVICE` or `ACTION`, as `ROS2-TOPIC`.

[The reference](docs/configuration.md#healthcheck--what-makes-a-service-healthy) has each command and the other keys of `healthcheck`; a `[services.healthcheck]` table of its own reads the same.

<picture>
   <source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/health-dark.png">
   <img src="docs/diagrams/health.png" width="960" alt="A service with a health check is starting until a run of its test passes, then healthy; retries failed runs in a row make it unhealthy, and the next passed run makes it healthy again. A failed run inside start_period is not counted. rbm apply waits for healthy; status and doctor say it. Below, a terminal: rbm status with its HEALTH column, HEALTHY, UNHEALTHY, a dash and STARTING.">
</picture>

- One `test`, and one pass is healthy. A failed run counts, `retries` failed runs in a row make the service unhealthy, and inside `start_period` a failure does not count: the service is starting.
- `rbm apply` waits for a service it brought up: `confirm_sec` to stay up, then until it is healthy, at most `start_period + retries × interval` from the moment it was brought up. Where it is not, the command exits with `101` and says why the check fails.
- `rbm status` shows `HEALTHY`, `UNHEALTHY` or `STARTING` in a `HEALTH` column, with what fails in the hint, and `-` for a service without a `healthcheck` or one that is not running; `--json` has it as `health`. `rbm doctor` reports it as well.
- A `LOG` check passes once its line is in the log since the service was started. The journal is read as `rbm status` runs, with no password asked: where it may not be read, the check says so.
- The check is run by the command that asks for it, at most once every `interval`: nothing runs in the background. `CMD`, `CMD-SHELL` and the commands of ROS run in the environment of the service, after its `source_scripts`, as its own command does.

## Watching the services

Three commands read what the machine says and change nothing: `rbm status` for what the services are doing, `rbm logs` for what they wrote, and `rbm doctor` for what is wrong with the machine and the file.

### `rbm status`

One line per service: its state, how long it has been up, and what to do about one that fails. A service is named with or without its suffix, Tab completes the names, and no root is needed. `--json` prints the same for a tool, `--watch` draws it again every second, and `--check` exits with `1` where `rbm apply` would change something, as the [action reference](#action-reference) says.

<picture>
   <source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/lifecycle-dark.png">
   <img src="docs/diagrams/lifecycle.png" width="960" alt="rbm status shows a service as MISSING, INACTIVE, ACTIVE, RESTARTING or FAILED. rbm apply brings a missing service up or restarts a running one, rbm stop and rbm uninstall bring it back, a service that exits is restarted until the start limit is hit, and rbm restart brings a failed one up. Below, a terminal: rbm status with a service in each state.">
</picture>

### Logs (`rbm logs`)

```bash
rbm logs                  # every service, in a viewer on a terminal
rbm logs talker listener  # the services named
rbm logs --recent         # the last lines, printed plain
rbm logs --lines 40       # more of the past to start with
```

On a terminal, `rbm logs` is a viewer over the last `--lines N` lines (100 by default) of the services and what they write next. Each line is `<time> <service> <message>`: the time dim, the service in a color of its own, and the message red for an error and yellow for a warning where the journal knows the priority. Long lines wrap, and what a service printed for a terminal is shown as a terminal would show it, the text of a hyperlink kept and its escapes not.

<img src="docs/screenshots/logs.png" width="1235" alt="rbm logs shows twelve lines of four services, each the dim time, the service in a color of its own and its message, a warning in yellow and an error in red, and under them a status line with the keys and the services">

- **Scroll back** with the arrows, PgUp, PgDn, Home and End: following pauses, and the status line counts what came since, `following paused, 12 new lines · End to follow again`. End follows again.
- **Filter** with `/`: type what a line is to contain, Enter applies it, Esc cancels; Esc with nothing typed clears the filter.
- **Wrap** with `w`: a long line over several rows, or on one, cut with `...`.
- **Leave** with `q` or Ctrl+C: the screen is as it was.

Without a terminal, or with `--recent`, the same lines are printed plain, one per line, as `HH:MM:SS SERVICE MESSAGE`, for a script to read. The time is that of the entry in the journal; under launchd the log is a file that keeps no times, and the time is when the line was read.

### Health check (`rbm doctor`)

`rbm doctor` checks this machine and the `rbm.toml` in reach in one pass, and says of each thing whether it is as it should be: that systemd runs, launchd on macOS; which ROS is installed; that every script of `source_scripts` is there; that every workspace with packages is built; that the command of every service is found after sourcing; that every unit file is in place as its file describes it, and its service as its file wants it; whether this user may read the journal; and whether `ROS_DOMAIN_ID`, `RMW_IMPLEMENTATION` and `ROS_LOCALHOST_ONLY` mean the same in this shell as for the services. It needs no root, no network and no password, changes nothing, and takes the file options every command takes. With no `rbm.toml` in reach, the machine is checked alone and one warning says so.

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

Each check is one line, `ok`, `warning` or `error`, with a `help:` line where there is something to do; `--verbose` adds what each one looked at. The exit code is `101` with any error and `0` otherwise, whatever the warnings, so a script can tell. `--json` prints the same checks as one document on stdout, for the VS Code extension and other tools:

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

## Setting up the shell (`rbm set`)

`rbm set` opens a panel of what a shell needs to work with the services, each setting a row with what the files have now: the DDS variables, the defaults of `colcon build`, the completion of each shell and, on WSL, systemd. The files are this user's; with `--global` they are those of the machine, and the password is asked for before the panel opens.

```bash
rbm set                  # the panel
rbm set --recommended    # the values rbm recommends, without a question
rbm set --dry-run        # the panel too, where saving only lists what would be written
```

- The arrows move, PgUp and PgDn by a page, and typing narrows the rows, as in the lists of [`rbm add`](#adding-services-interactively-rbm-add). Enter changes the row under the cursor: a list of its values, or a line to type with them under it. `unset` takes the setting out of the files, and a value that makes no sense is said there and asked again.
- Nothing is written until the panel is saved, on its **`save`** row or with **Ctrl+S**. A changed row shows what will be written and what is there now, as `0 (was 42)`, and the title says how many rows there are to write. Esc leaves without writing, after asking where a row was changed.
- Three rows set every setting at once: **all recommended**, the values rbm recommends; **all defaults**, what ROS 2 and colcon start with, written out; and **all clear**, nothing of rbm's left in the files.

| Setting               | What rbm recommends                                             |
| --------------------- | --------------------------------------------------------------- |
| `ROS_DOMAIN_ID`       | The domain the nearest `rbm.toml` gives its services, else `0`  |
| `RMW_IMPLEMENTATION`  | `rmw_cyclonedds_cpp`, where CycloneDDS is installed             |
| `ROS_LOCALHOST_ONLY`  | `1`, the traffic of ROS stays on this machine                   |
| `--symlink-install`   | On: the sources are linked into the install                     |
| Shell completion      | Installed, for the shells that are without it                   |
| systemd in WSL        | On, on WSL: systemd starts with it and runs the services        |

Where nobody can answer, as with `--recommended`, `--force` or without a terminal, the recommended values are written.

`--recommended`, `--global`, `--force` and `--dry-run` are the options of `rbm set` itself, and go before or after a subcommand. Each subcommand does one of the panel's parts, with options in place of the rows: `ros2`, `completion` and `colcon`; `catkin` configures the catkin of a ROS 1 workspace, and `wsl` turns systemd on in WSL. [ROS DDS environment](#ros-dds-environment-rbm-set-ros2), [Defaults for `colcon build`](#defaults-for-colcon-build-rbm-set-colcon), [The configuration of `catkin build`](#the-configuration-of-catkin-build-rbm-set-catkin) and [WSL](#wsl-rbm-set-wsl) below take four of them in turn, and `completion` is under [Shell completion](#shell-completion).

## ROS DDS environment (`rbm set ros2`)

`rbm set ros2` writes the ROS DDS variables into the startup files of the user's shells, for the terminals where `ros2 topic echo` and the like run. The services get theirs from the `environment` of `[default]` instead.

<picture>
   <source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/set-dark.png">
   <img src="docs/diagrams/set.png" width="960" alt="The three DDS variables go two ways: rbm apply writes them from the default table of rbm.toml into the unit files the services run with, and rbm set ros2 writes them into the startup files every new shell reads. rbm doctor compares this shell's values with the services'. Below, a terminal: the panel of rbm set, the DDS variables with what the files have, colcon's defaults, the completion, and the rows that save.">
</picture>

The options of a subcommand go after its name; one given before it is refused with a tip that says where it goes.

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

The files are `~/.bashrc`, `~/.bash_profile` (or `.profile`), `~/.zshrc` and the `config.fish` of fish, `$XDG_CONFIG_HOME/fish/config.fish` when `XDG_CONFIG_HOME` is set and `~/.config/fish/config.fish` otherwise, for the shells that are installed or whose file is there already. `--global` writes `/etc/profile` and `/etc/environment` instead, as root. A startup file that only root may write is written as root too: the password is asked for before the first question.

- **Existing assignments change in place.** An assignment a file already has is changed where it is, never duplicated.
- **The rest goes into one block of rbm's**, at the end of the file, which `rbm set ros2` finds again next time.
- **`--dry-run` lists every file and the line it would get**, and writes nothing.

`rbm set completion` manages the shell completion, which is [dynamic](#shell-completion): `generate SHELL` prints the script of one shell, `install` puts the files where bash, zsh and fish look and adds the startup-file hook some need, and `uninstall` removes both. `--user` and `--global` choose between the files of this user and those of the machine, `--shell` names the shells instead of all three, `--no-rc` leaves the startup files alone, and `--root DIR` stages everything under a directory, for packages.

## Defaults for `colcon build` (`rbm set colcon`)

`colcon build` reads its defaults from one YAML file, and `rbm set colcon` writes options into it, so that every `colcon build` of this user uses them, those of [Building](#building-rbm-build) too:

```bash
rbm set colcon --symlink-install                 # from now on the sources are linked, not copied
rbm set colcon --executor sequential --parallel-workers 4
rbm set colcon --event-handlers console_direct+ console_cohesion-
rbm set colcon --cmake-args "-DCMAKE_BUILD_TYPE=Release"
rbm set colcon --option cmake-clean-cache on     # any other option, by its name in the file
rbm set colcon                                   # shows what is set, as the options are typed
rbm set colcon --symlink-install off             # taken out of the file again
rbm set colcon --global --symlink-install        # for every user of the machine
```

| Option                             | The option of colcon  | What the file gets                                     |
| ---------------------------------- | --------------------- | ------------------------------------------------------ |
| `--symlink-install [ON\|OFF]`      | `--symlink-install`   | `symlink-install: true`                                |
| `--merge-install [ON\|OFF]`        | `--merge-install`     | `merge-install: true`                                  |
| `--continue-on-error [ON\|OFF]`    | `--continue-on-error` | `continue-on-error: true`                              |
| `--executor <EXECUTOR\|OFF>`       | `--executor`          | `executor: sequential`                                 |
| `--parallel-workers <N\|OFF>`      | `--parallel-workers`  | `parallel-workers: 4`                                  |
| `--event-handlers <HANDLER…\|OFF>` | `--event-handlers`    | `event-handlers: [console_direct+, console_cohesion-]` |
| `--cmake-args <ARGS\|OFF>`         | `--cmake-args`        | `cmake-args: [-DCMAKE_BUILD_TYPE=Release]`             |
| `--cmake-target <TARGET\|OFF>`     | `--cmake-target`      | `cmake-target: install`                                |
| `--option <OPTION VALUE>`          | any other option      | `cmake-clean-cache: true`                              |

- **The file is the one colcon reads**: the one `COLCON_DEFAULTS_FILE` names, else `defaults.yaml` under `COLCON_HOME`, else `~/.colcon/defaults.yaml`. The options go under its `build` key, named as colcon names them, without their dashes. What is there is changed on its line, and the rest of the file stays as it is, comments and other verbs included.
- **`off` takes an option out of the file.** An option that is not in the file is no default: `false` there would only say what colcon starts with. When the last one is taken out, the `build` block goes with it.
- **Every option of `colcon build` goes in.** The eight above have a flag of their own; any other goes in by the name its key has in the file, as `--option packages-select a b` or `--option executor sequential`, with the value in the shape colcon reads for it and `off` to take it out. A name colcon has no option for, or a value in the wrong shape, is refused before anything is written. `Tab` offers the names, then what the one named takes.
- **What is set is shown as it would be typed to set it**, so that a line of it goes back onto a command line as it is.
- **A file colcon cannot read is refused**, rather than written into: colcon skips one that is not YAML or not a mapping of verbs, and so would lose what was added.
- **For the whole machine**, `--global` writes `/etc/colcon/defaults.yaml`, as root, and points the shells of the machine at it with `COLCON_DEFAULTS_FILE` in `/etc/profile` and `/etc/environment`, in the block of rbm's, since colcon has no file of its own for a machine. After a new terminal, every `colcon build` reads that file, whichever user runs it; in a shell pointed at it, `rbm set colcon` without `--global` refuses to write it and says why. A `colcon_defaults.yaml` in a workspace is read by colcon on top of it, for what is true there.

The options of `set colcon` go after `colcon`, as `rbm set colcon --dry-run`.

## The configuration of `catkin build` (`rbm set catkin`)

`catkin build`, the build tool of ROS 1 workspaces, keeps its settings per workspace, in the active profile under `.catkin_tools`. `rbm set catkin` writes them there, into the workspace of the nearest `rbm.toml` or of the one `--config` names:

```bash
rbm set catkin --install                         # install each package after building it, as a catkin_make workspace does
rbm set catkin --jobs 4 --cmake-args "-DCMAKE_BUILD_TYPE=Release"
rbm set catkin --buildlist demo --skiplist other
rbm set catkin --option devel_layout merged      # any other key, by its name in the file
rbm set catkin                                   # shows what is set, as the options are typed
rbm set catkin --install off                     # back to what catkin starts with
rbm set catkin --config ~/robot_ws/rbm.toml --install
```

| Option                           | The option of `catkin config` | What the file gets                         |
| -------------------------------- | ----------------------------- | ------------------------------------------ |
| `--install [ON\|OFF]`            | `--install`                   | `install: true`                            |
| `--isolate-install [ON\|OFF]`    | `--isolate-install`           | `isolate_install: true`                    |
| `--jobs <N\|OFF>`                | `--jobs`                      | `jobs_args: [-j4]`                         |
| `--buildlist <PKG…\|OFF>`        | `--buildlist`                 | `whitelist: [demo]`                        |
| `--skiplist <PKG…\|OFF>`         | `--skiplist`                  | `blacklist: [other]`                       |
| `--cmake-args <ARGS\|OFF>`       | `--cmake-args`                | `cmake_args: [-DCMAKE_BUILD_TYPE=Release]` |
| `--make-args <ARGS\|OFF>`        | `--make-args`                 | `make_args: [-j4]`                         |
| `--catkin-make-args <ARGS\|OFF>` | `--catkin-make-args`          | `catkin_make_args: [tests]`                |
| `--option <KEY VALUE>`           | any other key                 | `devel_layout: merged`                     |

- **The file is the one `catkin config` keeps**: `.catkin_tools/profiles/<profile>/config.yaml` of the workspace, where `<profile>` is the one made active with `catkin profile set`, `default` until then. It is written whole as catkin writes it, every key in its order, and `catkin config` reads it without a warning. Where catkin has not initialized the workspace yet, `.catkin_tools` is made as `catkin config --init` makes it; from then on [`rbm build`](#building-rbm-build) builds the workspace with catkin.
- **`off` is what catkin starts with.** catkin keeps every key in the file whatever happens, so `--install off` writes `install: false` and `--jobs off` an empty `jobs_args`; a file with nothing but what catkin starts with shows as nothing set.
- **One workspace, never a user or the whole machine.** catkin has no file for either, so `--user` and `--global` are refused with a tip to name the workspace with `--config FILE`.
- **Every key goes in.** The eight above have a flag of their own; any other goes in by its name in the file, as `--option devel_layout merged`, and `Tab` offers the names, then what the one named takes: the other profiles for `extends`, the packages of the workspace for a list.
- **A file catkin cannot read is refused**, rather than written into: one that is not YAML or not a mapping of keys.

The options of `set catkin` go after `catkin`, as `rbm set catkin --dry-run`.

## WSL (`rbm set wsl`)

WSL runs no systemd by default, so `rbm apply` has nothing to start the services with. `rbm set wsl` turns it on: it writes `systemd=true` into the `[boot]` section of `/etc/wsl.conf`, the file Windows reads when WSL starts, and asks for the password as for every file of the machine. Every other line of the file stays as it is, CRLF line endings included; where the key is there with another value, it is changed on its line. On WSL the panel of `rbm set` has it as a row, which `all recommended` turns on, and `rbm set --recommended` writes it without a question. Elsewhere the command is refused, and `--force` writes the file anyway.

```ini
[boot]
systemd=true
```

WSL reads the file when it starts, so the change takes a restart: `wsl --shutdown` in PowerShell, then open the shell again. `rbm set wsl` says so when it is done.

## CLI

```text
rbm [OPTIONS] <COMMAND>
```

Commands that change what the service manager runs need root, and ask for the password themselves when typed in a terminal: `rbm apply` is enough, `sudo` in front is not needed. From a script, where nobody could answer, such a command stops and says to rerun it with `sudo`, unless `SUDO_ASKPASS` names a program to ask with. A `--dry-run` changes nothing and needs no root, and neither does a command that finds its work done: `prune` with nothing to prune, `install` with every unit file in place already, `apply` with every service as its file wants it, `uninstall` with nothing installed, or `start` with its kind when every service is as asked already. `logs` and `status --long` ask the same way on systemd where this user may not read the journal of the machine, as do `rbm upgrade` for an install under `/usr/local` and `rbm set wsl` for `/etc/wsl.conf`. The other commands run as anyone.

| Command                                      | Short form  | What it does                                                                                                                     |
| -------------------------------------------- | ----------- | -------------------------------------------------------------------------------------------------------------------------------- |
| `rbm init`                                   |             | Writes `rbm.toml` for a workspace; `--demo`, the two demo nodes of ROS 2                                                         |
| `rbm add [TARGET]`                           |             | Adds services from the packages of the workspace; offers to build it first                                                       |
| `rbm build [SERVICE…] [-- …]`                |             | Builds what the services run with colcon or catkin, where they run; stops what runs the packages first                           |
| `rbm install [SERVICE…]`                     | `i`         | Builds first with `--build`; writes the unit files of the services named, or of the workspace; starts only what it stopped       |
| `rbm apply [SERVICE…]`                       |             | Writes the unit files; starts, enables and waits; restarts what `--build` built or whose file changed, removes what is gone      |
| `rbm start [SERVICE…]`                       |             | Starts services; with `--build`, builds first, after stopping what runs the packages, and brings them all up again               |
| `rbm stop [SERVICE…]`                        |             | Stops services                                                                                                                   |
| `rbm restart [SERVICE…]`                     |             | Restarts services; with `--build`, stops what was named, builds, and starts them again                                           |
| `rbm enable [SERVICE…]`                      |             | Enables services on boot                                                                                                         |
| `rbm disable [SERVICE…]`                     |             | Disables services on boot                                                                                                        |
| `rbm uninstall [SERVICE…]`                   |             | Stops, disables and removes the services named, or of the workspace                                                              |
| `rbm prune`                                  |             | Removes the units whose `rbm.toml` is gone                                                                                       |
| `rbm status [SERVICE…]`                      | `st`        | Shows what the services are doing and for how long; `--check` exits with 1 where `rbm apply` would change something              |
| `rbm logs [SERVICE…]`                        | `log`       | The logs of the services: a viewer on a terminal, plain lines otherwise                                                          |
| `rbm list`                                   | `ls`        | Prints the unit names, one per line                                                                                              |
| `rbm doctor`                                 |             | Checks the machine and the workspace, and says what to do about what is wrong                                                    |
| `rbm submodule …`                            |             | Shows the registered directories, registers and removes them                                                                     |
| `rbm set ros2 … \| completion … \| …`        |             | The DDS variables, the defaults of colcon and catkin, the completion and systemd on in WSL; on a panel, or what rbm recommends   |
| `rbm upgrade`                                |             | Replaces rbm with the latest release, where it was installed                                                                     |

A short form is the same command under a shorter spelling: `rbm ls` is `rbm list`. It takes the same options, and it completes on its own.

A service is named by its unit or without the suffix: `foxglove-bridge` is `foxglove-bridge.service`. Without names, a command takes a group of the workspace:

- `start` and `enable` take every service that is not `start = "manual"`.
- `stop` and `disable` take every service that is not `stop = "manual"`.
- `restart` takes both.
- `--all` includes the ones left out.

`install`, `apply` and `uninstall` take the services named as well, as many as needed, to put one in place, bring it up or take it down on its own: `rbm install driver` writes that unit file alone, and `rbm apply driver` starts it, though `start = "manual"`. Named, a service is started and taken down whatever `start` and `stop` say, and `uninstall` asks nothing about the submodules.

`--dry-run` lists what would be done without changing anything, and needs no root; `--force` takes yes for every question. A question on a terminal is answered with the arrow keys, or by typing, and cancelled with Esc or Ctrl+C, which cancels the command too, so that nothing is done. Each help page lists only what its command takes:

| Option                      | Commands                                                                                    | What it does                                                                           |
| --------------------------- | ------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| `-c`, `--user`, `--global`  | Every command but `set` and `upgrade`                                                       | Which `rbm.toml` is worked on                                                          |
| `-b`, `--build`             | `install`, `apply`, `start`, `restart`                                                      | Build what the services run first, as `rbm build` does                                 |
| `--stop[=SERVICES]`         | `build`, and the four above with `--build`                                                  | Stop what runs the packages first, without asking; after `=`, those only               |
| `--no-stop`                 | The same                                                                                    | Build as the services run, and ask nothing                                             |
| `-a`, `--all`               | `install`, `apply`, `uninstall`, and `start` with its kind                                  | Include the services kept out of the group by `start = "manual"` or `stop = "manual"`  |
| `-f`, `--force`             | `init`, `install`, `apply`, `uninstall`, `prune`, `set`, `submodule add` and `remove`       | Take yes for every question, in `rbm set` what rbm recommends                          |
| `-d`, `--dry-run`           | The same, `start` with its kind, `build`, `upgrade`, and `set` but `completion`             | List what would be done without changing anything                                      |
| `--color`, `-v`, `-q`       | Every command                                                                               | As in Cargo: coloring, diagnostic details, no status lines                             |

`start` and its kind ask nothing, so they take no `--force`, and `submodule status` only looks. What is left is each command's own: `--minimal` and `--demo` for `init`; `-l`, `--machine`, `--json`, `--watch` and `--check` for `status`; `--wait` for `apply`; `-r` and `--lines N` for `logs`; `--machine` for `list`; and `--all-packages`, `--external` (`-e`) and `--apply` (`-a`) for `add`. A tool stands in for the person at the terminal with `--list`, and with the answers on the command line: `--launch`, `--run`, `--argument`, `--param`, `--params-file`, `--name`, `--description`, `--replace` and `-y`. `rbm submodule` takes the file options before or after its subcommand, and `submodule status` takes `--json`.

**Actions:** `init` · `install` · `apply` · `uninstall` · `start` · `stop` · `restart` · `enable` · `disable` · `status` · `logs` · `list` · `prune` · `add` · `build` · `submodule` · `set` · `upgrade` · `doctor`

### Action reference

- **`init`** — Scaffolds a default `rbm.toml` in the current directory: notes on what a service can say and on the commands, a commented example of each kind of service, and `[default]` filled in with the ROS installation under `/opt/ros` and the `ROS_DOMAIN_ID` of the shell. The file names no account and no shell: the services run as whoever deploys them. Use `--force` to write it again, `--config FILE` to write elsewhere, `--minimal` for a short file without the notes, or `--demo` for a file that runs the two demo nodes of ROS 2, talker and listener. See [Init](#init).
- **`install`** — Writes the unit files of the services named, or of the workspace, and reloads systemd; nothing is started, so that the files can be inspected with `systemctl cat` first. A service with a source script missing is skipped with a warning, and the others are still installed. A unit file in place as `rbm.toml` describes it is left as it is and said to be unchanged; with every one in place already, no password is asked for. Under launchd a plist in place would come up at the next boot by itself, so it is kept from it until `rbm apply`. With `--build`, what the services run is built first, as `rbm build` builds it, stopping what runs the packages and starting it again after the build. **Requires root.**
- **`apply`** — Brings the machine in line with `rbm.toml`: the unit files are written, the services started and enabled on boot, and a service that runs a unit file written again is restarted. A service with `start = "manual"` is installed but not started, unless it is named; one with `enable = false` is started but not enabled. A service that is active, and enabled, as its file wants already is left alone and counted as running already. Without a service named, what the file no longer defines is taken down first; only the units this file owns are touched. What was started or restarted is then waited for, two seconds by default as `confirm_sec` of `[apply]` says, and asked once whether it stayed up: a service that did not is reported with how it ended, `rbm apply` exits with 101, and the help names `rbm logs` for it. Where a service says what makes it [healthy](#health-checks), it is waited for after that until it is, at most `start_period + retries × interval` from the moment it was brought up; one that does not is reported with why its check fails, and fails `apply` the same way. `--wait SEC` caps both waits, and a dry run waits for nothing. With `--build`, what the services run is built first, as `rbm build` builds it, what runs the packages is stopped before it and started again after it, and every service of the build that still runs is restarted. **Requires root.**
- **`uninstall`** — Stops, disables and removes the services named, or of the workspace. From the workspace that registers submodules, their services are asked about first, unless the services are named; from inside one, it is the only one on the line. A service with `stop = "manual"` is kept unless `--all` is given or it is named. A service with neither a unit file in place nor anything systemd knows of it is not installed, and said so; with none installed, no password is asked for. **Requires root.**
- **`prune`** — Git has `git prune` for what nothing refers to any more; `rbm prune` stops, disables and removes the units whose `rbm.toml` is gone, after a directory was moved or deleted. `--dry-run` lists them, and with nothing to prune no password is asked for. **Requires root.**
- **`start`, `stop`, `restart`, `enable`, `disable`** — Act on the services named, or on a group of the workspace. A service that is as asked already, running, stopped, enabled or disabled, is left alone and said; where every one is, no password is asked for. With `--build`, `start` and `restart` build what the services run first, as `rbm build` builds it, after stopping what runs the packages; `start` then brings up again what it built and finds running already, as what it runs is new, and `restart` asks nothing about stopping, as it stops what was named anyway. **Require root.**
- **`status`** — One line per service, as in the [Quick start](#quick-start): its state, `RESTARTING` where the service manager starts a failed one again, what became of its unit file, how long it has been up, and what to do about one that fails, with how its last run ended and how often it was restarted. `--long` shows the full status from the service manager with the last log lines, and asks for root where this user may not read the journal, as `logs` does. `--machine` shows every unit rbm manages on the machine, whichever file declares it, grouped by that file. `--json` prints what is shown as one JSON document on stdout, for a tool to read: the family with its workspaces, or the machine's units, with everything the service manager says of each unit besides: `active_state` and `load_state`, how long it has been active in `active_for_seconds`, how often it was started again in `restarts`, and how its last run ended in `result` and `exit`. A service in a restart loop has the state `restarting`, counted under `failed` as in the text and listed in `restarting`. Where a service shown has [health checks](#health-checks), a `HEALTH` column says `HEALTHY`, `UNHEALTHY` or `STARTING`, and `--json` has it as `health`; `rbm submodule status --json` does the same for what is registered. `--watch` draws it all again every second until Ctrl+C, which ends it with exit code 0; on a terminal the screen is cleared first, and with `--json` one document comes each time. `--check` is for a script: it exits with `0` where every service shown is as its `rbm.toml` wants it, as `apply` would find nothing to do, and with `1` after an `error:` line that says to run `rbm apply` otherwise; with `--watch` the code is that of the last drawing. It needs no root, and takes neither `--long` nor `--machine`.
- **`logs`** — What the services wrote, each line with its time and its service, the journal under systemd and a file per service under launchd: in a viewer on a terminal, following until `q`; as plain lines without one or with `--recent`. `--lines N` says how many lines of the past come first, 100 by default. The journal of the machine is read by root and by a group such as `systemd-journal`: where this user may not, the password is asked for as by the commands that need root. See [Logs](#logs-rbm-logs).
- **`list`** — The unit names, one per line, for a script to read one from each. With `--machine`, every unit rbm manages on the machine.
- **`add`** — The wizard over the packages of the workspace, and with `--external` over what its source scripts bring in from outside. On a workspace that is not built it offers to run `rbm build` first. No root is needed unless `--apply`, or only root may write the `rbm.toml`. `--list` prints what could be added as JSON, and `--yes` writes a package named without a question. See [Adding services interactively](#adding-services-interactively-rbm-add).
- **`build`** — `colcon build` or `catkin build` where the services run, whichever keeps the workspace: the packages the named services run, with `--packages-select` or with `--no-deps` in the directory of each; without a name, every workspace of the tree whole. What follows `--` goes to the build tool as it is, and its exit status is rbm's. See [Building](#building-rbm-build).
- **`submodule`** — What a workspace registers, in the way of `git submodule`. See [Submodules](#submodules).
- **`set`** — A panel over what a shell needs for ROS 2: the DDS variables, the defaults of `colcon build` and the shell completion, each a row with what the files have, changed one at a time and written together. `--recommended` takes the values rbm recommends without a question, and `ros2`, `completion` and `colcon` each do one of the three on their own; `catkin` configures the catkin of a ROS 1 workspace, and `wsl` turns systemd on in WSL. See [Setting up the shell](#setting-up-the-shell-rbm-set).
- **`upgrade`** — Brings the latest release to the rbm that runs, where `install.sh` put it: `/usr/local/bin` for all users, `~/.local/bin` for one. The installer of a release is built into the binary: it downloads the release, checks its `SHA256SUMS` and replaces the binary, and nothing else. With the latest release in place already nothing is downloaded and no password is asked for. `--releases URL` names another index, `--beta` brings the latest pre-release, and `--release` the latest release from a beta or a newer rbm. **Requires root for all users.** See [Upgrade](#upgrade).
- **`doctor`** — Checks the machine and the `rbm.toml` in reach in one go: the service manager, the ROS on the machine, the source scripts, the build, the commands the services run, the unit files and their state, the journal, the DDS variables of the shell, and whether the services with health checks are healthy. Each line says what is wrong and what to do, and the exit code is `101` with any error. `--json` prints the same as one document, for a tool to read. See [Health check](#health-check-rbm-doctor).

### Exit codes

| Code  | When                                                             |
| ----- | ---------------------------------------------------------------- |
| `0`   | It worked, or there was nothing to do                            |
| `1`   | With `rbm status --check`: a service is not as its file wants    |
| `2`   | The command line was wrong, as `clap` reports it                 |
| `101` | rbm could not do it; the error says what, and often what to do   |
| `130` | A question was cancelled with Esc or Ctrl+C                      |

`rbm status --long` runs `systemctl` and `launchctl` as they are, and exits with their status; `rbm logs` ends with the status of a `journalctl` or a `tail` that failed; `rbm build` does the same with `colcon` and `catkin`, and `rbm upgrade` with the installer of the release. `rbm doctor` exits with `101` when any of its checks is an error, and with `0` when there are warnings only.

`rbm apply` exits with `101` as well where a service it brought up did not stay up: a `warning:` line says how each ended, and the `help:` names `rbm logs` for it.

The columns of `rbm status` are as wide as their widest cell. In a terminal narrower than the table, the columns on the right are cut short with `...`: what to do about a failing service goes first, then the description; when the output goes to a file or a pipe, nothing is cut.

### Shell completion

Completion is dynamic: each installed file is a small registration script that asks `rbm` for the current candidates, so it is always in sync with the binary.

<picture>
   <source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/completion-dark.png">
   <img src="docs/diagrams/completion.png" width="960" alt="Sequence diagram of shell completion: the shell asks its small completion script on Tab, the script asks rbm, rbm reads the nearest rbm.toml and its family and answers ranked candidates, which the shell offers with what each is. Below, a terminal: zsh after two Tabs on rbm restart, foxglove-bridge inserted and the candidates listed with what each is.">
</picture>

- Commands and options complete by their beginning, and options only where the command takes them and no value belongs.
- An option that takes a value offers its values, not more options: `rbm set ros2 --rmw <Tab>` gives `cyclonedds` and `fastrtps`, `--domain-id` the default and the domain of this shell, `--localhost-only` `0` and `1`, with `--rmw=cy<Tab>` too.
- A service completes by its beginning, by a word inside its name (`bri` for `soem-bringup`) or by scattered letters (`dlt` for `demo-nodes-py-listener`), from the nearest `rbm.toml` and its family.
- `rbm install <Tab>` offers the services, as `start` does, and so do `apply` and `uninstall`: after a service the services again, as many as named, and the options of the command after `--`.
- zsh and fish show what each candidate is: a service by its description or its command, and by the file it comes from when that is another one, and a value by what it stands for; bash lists the names only, as its completion can show nothing beside a word.
- `--config` completes directories and the `rbm.toml` files inside them.
- `rbm add` offers the packages of the workspace, and with `--external` (`-e`) on the line those from outside it after them, the packages that came with ROS above all; only those with a launch file or an executable, as the wizard would skip the others. zsh and fish say where each one is from. What the source scripts bring in is read once a minute, so only the first Tab on a workspace waits for ROS.
- `rbm build` offers the services, and after its `--` the options of `colcon build`, or of `catkin build` where catkin keeps the workspace, with what each does: where one takes packages, the packages of the workspace; where one takes a word, those words; `--executor=se<Tab>` too. rbm answers in about ten milliseconds, where the completion that colcon ships starts Python and takes well over a second for the packages.
- `rbm set colcon` and `rbm set catkin` offer `on` and `off` for each of their flags, and for the others what the tool takes, with `off`; after `--option` the name of every option or key, then what the one named takes. What the file has set already is said to be.
- `rbm submodule status` and `remove` offer the registered directories, and `add` the directories below the workspace, as they would be typed from here.
- Where a command has subcommands, `Tab` offers them with the options that go before them: `rbm set <Tab>` gives `ros2`, `completion`, `colcon`, `catkin` and `wsl`, then `--recommended`, `--force`, `--dry-run` and `--global`.
- Options come in blocks, what the command sets first: `rbm set ros2 --<Tab>` offers `--domain-id`, `--rmw` and `--localhost-only`, then `--force`, `--dry-run` and `--global`, then what every command takes, and `--help` last.

| Shell | Works after install                |
| ----- | ---------------------------------- |
| bash  | Immediately, on the next Tab       |
| zsh   | A new zsh session, or `exec zsh`   |
| fish  | A new fish session, or `exec fish` |

Where bash-completion is missing, `rbm set completion install` names the command that installs it for the package manager of the machine: `sudo apt install bash-completion` on Debian and Ubuntu, `brew install bash-completion@2` on macOS.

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

### A service is `UNHEALTHY`

`rbm status` says why its check fails, and `rbm logs` what it wrote. The test runs in the environment of the service: a `ROS2-TOPIC` check under another `ROS_DOMAIN_ID` sees nothing published, and a `LOG` line is looked for since the service was started, so one it printed before its last start does not count.

### Does `apply` or `uninstall` touch my *other* projects?

No. Every command works on the nearest `rbm.toml`, and a unit is only written, started or removed on what its own file says. Only a workspace that registers others in `submodules` takes them along. Units whose `rbm.toml` is gone belong to `rbm prune`, and only those.

### How do I run a command across several projects at once?

Register them: `rbm submodule add PATH…` in the workspace above, then run the command there. `rbm status --machine` and `rbm list --machine` show every unit rbm manages on the machine, whichever file declares it.

### How do I keep a service running when I stop the rest?

Set `stop = "manual"` on it. Then `stop`, `disable`, `apply` and `uninstall` all leave it running, so it survives stopping or restarting the rest of the stack. To stop it anyway, name it or pass `--all`. The mirror option `start = "manual"` does the same for starting and is useful for on-demand services such as Foxglove.

### Where does rbm store its data?

Nowhere else: each unit file, and each plist, ends with the `rbm.toml` it came from and a checksum of all the lines before, so there is no database to fall out of date. `status --machine` and `list --machine` find the units by those lines.

### Why does `rbm` ask for my password?

A command that changes system services, or the files of the machine, needs root. Typed in a terminal, `rbm apply` runs again through `sudo` with the same arguments, and `sudo` asks for the password right there: on the terminal, or on standard input where that is the only terminal, as under a tool that opens one for the command. With `SUDO_ASKPASS` set, that program asks instead, terminal or not. `sudo` in front works as always, and from a script, where nobody could answer, the command stops and says to rerun it that way. The password is asked for only once what needs no root is done, so a wrong name is told first. Either way, only a file owned by root, or by the user who typed the command, is run.

The same is asked for a config file, or a shell startup file, that only root may write; for `logs` and `status --long` where this user may not read the journal of the machine; and for `rbm upgrade` of an install under `/usr/local`. Joining the group `systemd-journal` spares the journal, which the note before the password says: `sudo usermod -aG systemd-journal $USER`, then a new login. A `--dry-run` changes nothing, so it needs no root, and neither does a command that finds its work done: `prune` with nothing to prune, `install` with every unit file in place already, `apply` with every service as its file wants it, `uninstall` with nothing installed, or `start` with its kind when every service is as asked already.

### Under WSL?

Yes, once systemd is on there, which it is not by default: run `rbm set wsl`, then `wsl --shutdown` in PowerShell and open the shell again. From then on `rbm apply` and the other commands work as on any Linux machine, with the files of the workspace where they are.

### Can the services run on macOS?

Yes, under launchd. There `rbm init` writes the file for it, with `[launchd]` in place of `[systemd]`, and the commands are the same: `rbm apply` puts a plist per service into `/Library/LaunchDaemons`, brings the services up and enables them on boot. What a service prints goes to `/Library/Logs/rbm/<name>.log`, which `rbm logs` follows, as launchd has no journal. A service takes no `options` there, and one that needs capabilities runs as root.

## Development

```bash
cargo build
cargo test                # unit and integration tests
cargo clippy --all-targets -- -D warnings
cargo fmt --all --check
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --document-private-items   # links in the docs
shellcheck scripts/*.sh
```

[ARCHITECTURE.md](ARCHITECTURE.md) has the layout of the source, how each part works, how a command is added, and how a release is made.

## Contributing

Contributions are welcome: open issues or submit pull requests for bug fixes, improvements or new features. [ARCHITECTURE.md](ARCHITECTURE.md) says how the source is laid out and checked.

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
