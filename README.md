# rbm

Boot Manager for ROS projects.

`rbm` turns what a ROS workspace declares in one `rbm.toml` into systemd
services. It replaces the `ros2_services.yaml` and the generated Makefile of
`ros2-systemd-manager` with a single binary that ships its own dynamic shell
completion: on every Tab the installed script asks `rbm` for the candidates,
so services, commands and options complete without regenerating any file.

```bash
cd ~/robot_ws
rbm init            # writes rbm.toml, filled in from this machine
rbm add             # asks which packages to run, and how
sudo rbm apply      # writes the unit files, starts the services, enables them on boot
rbm status
```

```text
Services: 5, Active: 4, Inactive: 1, Failed: 0
========================================================
  [00] [ACTIVE] <talker.service> starts on boot  ROS 2 demo: publishes Hello World
  [01] [ACTIVE] <listener.service> starts on boot  ROS 2 demo: hears what the talker says
  [02] [ACTIVE] <py-listener.service> starts on boot  ROS 2 demo in Python, renamed
  [03] [INACTIVE] <manual-demo.service> does not start on boot  Started only when named
  [04] [MISSING] <driver-node.service> not installed; run `rbm apply`
```

## The config file

Every command works on the nearest `rbm.toml`: the one in the current
directory, or in the nearest directory above it. A directory anywhere below a
workspace belongs to it.

```text
$ rbm list
error: no rbm.toml was found in /home/ros or any directory above it

help: run `rbm init` here to create one, or select one with `--config FILE`, `--user` or `--global`
```

Three options name another file. Each goes before or after the command name,
and one given after it wins. `rbm init` takes the same options to say where
to write.

| Option                  | Works on                                                           |
| ----------------------- | ------------------------------------------------------------------ |
| `--config FILE` (`-c`)  | That file alone, wherever it is                                    |
| `--user`                | The `rbm.toml` in the home directory, as if the command ran there  |
| `--global`              | `/etc/rbm.toml`, as if the command ran there                       |

### What the file says

```toml
# Directories below this one that have an rbm.toml of their own, at any depth.
# The commands run here cover their services too.
submodules = ["perception", "src/driver_ws"]

# How the services run, unless one of them says otherwise.
[runtime]
user = "ros"
group = "ros"
home = "/home/ros"
shell = "/bin/bash"
restart = "on-failure"
restart_sec = 3
# Sourced before a command runs; a relative path starts at the workspace.
setup = ["/opt/ros/jazzy/setup.bash", "install/setup.bash"]

# Variables for every service.
[environment]
ROS_DOMAIN_ID = 42
ROS_LOCALHOST_ONLY = "1"

# A service becomes <name>.service. Only name and command are needed.
[[service]]
name = "bringup"
command = "ros2 launch robot_bringup robot.launch.py"
description = "Everything the robot needs before it moves"
requires = ["power"]
options = ["CPUAffinity=2 3"]

[[service]]
name = "power"
command = "ros2 run power_driver power_node"
# A driver that must come back whatever happened: in place of [runtime].
restart = "always"
restart_sec = 1

[[service]]
name = "foxglove-bridge"
command = "ros2 launch foxglove_bridge foxglove_bridge_launch.xml"
# A package that came with ROS: the service sources only that.
setup = ["/opt/ros/jazzy/setup.bash"]
# Started only when named, and not on boot.
start = "manual"

[[service]]
name = "teleop"
command = "ros2 run teleop teleop_node"
# Left running by apply, update and uninstall.
stop = "manual"
# Started, but not on boot.
enable = false
environment = { RCUTILS_COLORIZED_OUTPUT = "0" }
```

| Key                                | What it says                                                                                                 |
| ---------------------------------- | ------------------------------------------------------------------------------------------------------------ |
| `submodules`                       | Directories below this one that have an `rbm.toml` of their own, at any depth. See [Submodules](#submodules) |
| `[systemd] unit_dir`               | Where the unit files go: `/etc/systemd/system` unless set                                                    |
| `[systemd] wanted_by`              | The target that brings the services up at boot: `multi-user.target` unless set                               |
| `[runtime] user`, `group`          | The account the services run as. `user` is `root` unless set                                                 |
| `[runtime] home`                   | Its `HOME`: the home directory of the account unless set                                                     |
| `[runtime] shell`                  | The shell that sources `setup` and runs `command`: `/bin/bash`                                               |
| `[runtime] restart`, `restart_sec` | `Restart=` and `RestartSec=` of the units: `on-failure` and `3`                                              |
| `[runtime] setup`                  | Scripts a shell sources before it runs a command. Relative to the directory of the service                   |
| `[environment]`                    | Variables for every service, each a string, an integer or a boolean                                          |

Apart from `shell`, every key of `[runtime]` can be set on one service
alone, and every service has these keys of its own:

| Key                              | What it says                                                                                                                  |
| -------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| `name`                           | Required. The service is `<name>.service`, and is called that on the command line with or without the suffix                  |
| `command`                        | Required. What runs once `setup` is sourced, as it would be typed                                                             |
| `description`                    | What systemd shows for the unit: the unit name unless set                                                                     |
| `dir`                            | Where it runs, and where a relative `setup` starts: the directory of the file                                                 |
| `requires`                       | Services of the same file that must be up first: `Requires=` and `After=`                                                     |
| `options`                        | More lines for the `[Service]` section, as systemd takes them                                                                 |
| `user`, `group`, `home`, `setup` | What `[runtime]` says, for this service alone                                                                                 |
| `environment`                    | Variables on top of `[environment]`, written on one line as `{ KEY = "value" }`                                               |
| `restart`, `restart_sec`         | `Restart=` and `RestartSec=` for this unit alone, in place of `[runtime]`                                                     |
| `start = "manual"`               | Started only when named, and not on boot                                                                                      |
| `stop = "manual"`                | Stopped, disabled or removed only when named. `apply`, `update` and `uninstall` leave it running unless its unit file changed |
| `enable`                         | Whether to start on boot: `true` unless set                                                                                   |

### Submodules

A workspace can register directories below it that have an `rbm.toml` of
their own, the way a Git repository has submodules.

- From the directory that registers them, a command without service names acts on its own services and on those of every registered submodule, recursively.
- The path may go as deep as it needs to: `src/driver_ws` is a workspace two directories down, and what it registers in turn is followed as well.
- From inside one of them, the same command acts on that workspace alone, and on what it registers.
- Either way, a service of any of them can be named: `rbm restart driver-node` works from both directories.
- `rbm status` and `rbm list` show the own services first, then the rest of the family after a divider, those of the files above included, registered or not.
- A registered directory that is not there, or whose `rbm.toml` cannot be read, is only warned about: the command goes on with the workspaces that are.
- `rbm init` inside a workspace asks whether to register the new file in the one above; `--force` answers yes.
- `rbm submodule` lists what is registered, one line per directory, and its `add` and `remove` keep the list current. See [`rbm submodule`](#rbm-submodule).

## Commands

Commands that change what systemd runs need root: `sudo rbm apply`. The others
run as anyone.

| Command                       | Short form | What it does                                                                             | Replaces                    |
| ----------------------------- | ---------- | ---------------------------------------------------------------------------------------- | --------------------------- |
| `rbm init`                    |            | Writes `rbm.toml` for a workspace                                                        | `ros2-systemd-manager init` |
| `rbm add [TARGET]`            |            | Adds services by looking into the packages of the workspace                              | `ros2-systemd-manager add`  |
| `sudo rbm install`            |            | Writes the unit files; nothing is started                                                | `make install`              |
| `sudo rbm apply`              | `up`       | Writes the unit files, starts the services, enables them on boot                         | `make apply`                |
| `sudo rbm update`             |            | Stops what it deployed before, removes what the file no longer has, applies              | `make update`               |
| `sudo rbm start [SERVICE…]`   | `on`       | Starts services                                                                          | `make start`                |
| `sudo rbm stop [SERVICE…]`    | `off`      | Stops services                                                                           | `make stop`                 |
| `sudo rbm restart [SERVICE…]` | `cycle`    | Restarts services                                                                        | `make restart`              |
| `sudo rbm enable [SERVICE…]`  |            | Enables services on boot                                                                 | `make enable`               |
| `sudo rbm disable [SERVICE…]` |            | Disables services on boot                                                                | `make disable`              |
| `sudo rbm uninstall`          | `down`     | Stops, disables and removes the services                                                 | `make uninstall`            |
| `sudo rbm prune`              |            | Removes the units whose `rbm.toml` is gone                                               |                             |
| `rbm status [SERVICE…]`       | `st`       | Shows what the services are doing                                                        | `make status`               |
| `rbm logs [SERVICE…]`         | `log`      | Follows the journal of the services                                                      | `make logs`                 |
| `rbm list`                    | `ls`       | Prints the unit names, one per line                                                      | `make list`                 |
| `rbm submodule …`             |            | Shows the registered directories, registers and removes them                             | `git submodule`             |
| `rbm set [completion …]`      |            | Writes the ROS DDS variables into shell startup files, and installs the shell completion | `ros2-systemd-manager set`  |

A short form is the same command under another name: `rbm ls` is `rbm list`,
it takes the same options, and it completes on its own.

A service is named by its unit or without the suffix: `talker` is
`talker.service`. Without names, a command takes a group of the workspace:

- `start` and `enable` take every service that is not `start = "manual"`.
- `stop` and `disable` take every service that is not `stop = "manual"`.
- `restart` takes both.
- `--all` includes the ones left out.

`--dry-run` lists what would be done without changing anything, and `--force`
takes yes for every question. Each help page lists only what its command
takes:

| Option                     | Commands                                                                                        | What it does                                                                          |
| -------------------------- | ----------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- |
| `-c`, `--user`, `--global` | Every command but `set`                                                                         | Which `rbm.toml` is worked on                                                         |
| `-a`, `--all`              | `install`, `apply`, `update`, `uninstall`, and `start` with its kind                            | Include the services kept out of the group by `start = "manual"` or `stop = "manual"` |
| `-f`, `--force`            | `init`, `install`, `apply`, `update`, `uninstall`, `prune`, `set`, `submodule add` and `remove` | Take yes for every question                                                           |
| `-d`, `--dry-run`          | The same, and `start` with its kind                                                             | List what would be done without changing anything                                     |
| `--color`, `-v`, `-q`      | Every command                                                                                   | As in Cargo: coloring, diagnostic details, no status lines                            |

`start` and its kind ask nothing, so they take no `--force`, and `submodule
status` only looks. What is left is each command's own: `-l` and `--machine`
for `status`, `-r` and `--lines N` for `logs`, `--machine` for `list`,
`--all-packages` and `-u` for `add`. `rbm submodule` takes the file options
before or after its subcommand.

### `rbm init`

Writes `rbm.toml` into the current directory, filled in from what the machine
has: the account running the command, and the ROS installation under
`/opt/ros`, the one the shell already sourced or the only one installed. ROS 2
and ROS 1 are found the same way, since all a workspace needs from either is
its `setup.bash`; what follows it differs. A ROS 2 workspace is built by
colcon into `install`, a ROS 1 one by catkin into `devel`, and ROS 1 needs a
master before anything else runs, so its file starts with a commented
`roscore` service.

A `ros2_services.yaml` of `ros2-systemd-manager` in the directory is turned
into `rbm.toml` when agreed to; the old file stays as it is. An existing
`rbm.toml` is only written again with `--force`. `--user` and `--global` write
`~/rbm.toml` and `/etc/rbm.toml`, the latter as root.

### `rbm add`

A wizard over the packages of the workspace, looked into through the ROS
command line after `setup` is sourced: `ros2` for ROS 2, `rospack` and
`roslaunch` for ROS 1. For each package it asks how to run it, a launch file or
an executable, then asks for every argument of a launch file and, on ROS 2,
for parameters. What it learns is appended to `rbm.toml` around the comments
already there.

ROS is asked in a clean environment with only the setup scripts sourced, which
is what a service gets, so that what the wizard finds is what the unit will
run. In ROS 1, a launch file below `launch/` is written by its path, since
`roslaunch` only knows the files at the top by name, and an executable is
whatever `rosrun` would find: under `lib/<package>` or in the package itself.

`TARGET` is a package name or a path inside the workspace, and `--all-packages`
takes every package. A new service is named after its package, with hyphens:
`demo_nodes_py` becomes `demo-nodes-py`. `-u` runs `rbm update` afterwards,
which needs root, so the whole thing is `sudo rbm add -u`.

Only packages installed under the workspace are offered. For one that came
with ROS, write the service by hand and give it a `setup` of its own.

### `rbm status`

One line per service, as above. `--long` shows the full `systemctl status`
with the last log lines. `--machine` shows every unit rbm manages on the
machine, whichever file declares it, grouped by that file.

### `rbm logs`

`journalctl` over the services, following until Ctrl+C. `--recent` prints the
last lines and exits; `--lines N` says how many, 100 by default. Reading the
journal of the machine needs root or a group such as `systemd-journal`.

### `rbm list`

The unit names, one per line, for a script to read one from each. With
`--machine`, every unit rbm manages on the machine.

### `rbm submodule`

What a workspace registers, in the way of `git submodule`. Without a
subcommand, or with `status [PATH…]`, one line for every registered directory,
as `git submodule status` writes them; what a registered workspace registers in
turn follows below it. A path keeps what it names, with the way down to it.

```console
$ rbm submodule
 perception (vision, detection)
   perception/src/driver_ws (driver)
-nowhere/deep (no rbm.toml)
!broken (cannot be read: broken/rbm.toml:1:15: unclosed array)
```

- A space marks a workspace, `-` a directory without an `rbm.toml`, and `!` one whose file cannot be read; in brackets are the services of its own file.
- `add PATH…` registers a directory below the workspace that has an `rbm.toml`, named by its path from here. The entry goes into the file above, comments and all. One without a file gets one, as `rbm init` writes it, when agreed to. With nothing named, the directories below that have a file and are not registered yet are offered, to tick any number of them.
- `remove PATH…` takes directories out of the list again. Nothing is uninstalled: `sudo rbm uninstall` in their directories does that.

### `rbm uninstall`

From the workspace that registers submodules, their services are asked about
first; from inside one, it is the only one on the line. A service with
`stop = "manual"` is kept unless `--all` is given.

### `rbm prune`

Git has `git prune` for what nothing refers to any more; `rbm prune` stops,
disables and removes the units whose `rbm.toml` is gone, after a directory
was moved or deleted. `--dry-run` lists them.

### `rbm set`

Writes the ROS DDS variables into the startup files of the user's shells, for
the terminals where `ros2 topic echo` and the like run. The services get
theirs from `[environment]` instead.

| Option                     | Variable                                     | Default                    |
| -------------------------- | -------------------------------------------- | -------------------------- |
| `--domain-id [N]`          | `ROS_DOMAIN_ID`                              | `0`                        |
| `--rmw [NAME]`             | `RMW_IMPLEMENTATION`                         | `rmw_cyclonedds_cpp`       |
| `--localhost-only [0\|1]`  | `ROS_LOCALHOST_ONLY`                         | `1`                        |

Only what was asked for is written. A flag given without a value, or no flag
at all, takes its default after a confirmation. `cyclonedds` and `fastrtps`
are short for the two middleware implementations ROS 2 ships with. An
assignment a file already has is changed where it is; the rest goes into one
block of rbm's at the end of the file, which `rbm set` finds again next time.
`--global` writes `/etc/profile` and `/etc/environment` instead, as root.

`rbm set completion` manages the shell completion, which is [dynamic](#shell-completion): `generate SHELL` prints the script of one shell, `install` puts the files where bash, zsh and fish look and adds the startup-file hook some need, and `uninstall` removes both. `--user` and `--global` choose between the files of this user and those of the machine, `--shell` names the shells instead of all three, `--no-rc` leaves the startup files alone, and `--root DIR` stages everything under a directory, for packages. It takes no option of `rbm set` itself.

## What a service becomes

Each service is one unit file, in `/etc/systemd/system` unless `unit_dir` says
otherwise, with two lines of rbm's own:

```ini
# Managed by rbm from /home/ros/robot_ws/rbm.toml
[Unit]
Description=Everything the robot needs before it moves
Requires=power.service
After=network-online.target power.service
Wants=network-online.target

[Service]
Type=simple
User=ros
Group=ros
WorkingDirectory=/home/ros/robot_ws
Environment=HOME=/home/ros
Environment=ROS_DOMAIN_ID=42
Environment=ROS_LOCALHOST_ONLY=1
ExecStart=/bin/bash -lc 'source "/opt/ros/jazzy/setup.bash" && source "/home/ros/robot_ws/install/setup.bash" && exec bash -c "$1"' rbm 'ros2 launch robot_bringup robot.launch.py'
Restart=on-failure
RestartSec=3

[Install]
WantedBy=multi-user.target
# rbm checksum: 5846658ed997353d
```

The login shell sources `setup` and hands the last word to a shell of its own,
so a command runs as the line that was typed: `ROS_DOMAIN_ID=1 ros2 …`,
`cd log && …`, a pipe. One that is a single program takes the place of both
shells and becomes the main process of the unit.

There is no other record of what rbm installed: the first line says which
`rbm.toml` a unit came from, and the checksum tells a file rbm wrote from one
somebody edited by hand. Such a file is shown as a diff before it is replaced.

A unit is only written, started or removed on what its `rbm.toml` says. Under
`sudo`, a file counts only when root or the user who ran `sudo` owns it, so
that nobody can put a service in a shared directory and wait for root to run
it.

## Shell completion

Completion is dynamic. Each installed file is a small registration script that
asks `rbm` for the current candidates, which keeps it in sync with the binary.

- Commands and options complete by their beginning, and options only where the command takes them and no value belongs.
- An option that takes a value offers its values, not more options: `rbm set --rmw <Tab>` gives `cyclonedds` and `fastrtps`, `--domain-id` the default and the domain of this shell, `--localhost-only` `0` and `1`, with `--rmw=cy<Tab>` too.
- A service completes by its beginning, by a word inside its name (`bri` for `ros2-soem-bringup`) or by scattered letters (`dlt` for `ros2-demo-listener`), from the nearest `rbm.toml` and its family.
- zsh and fish show what each candidate is: a service by its description or its command, and by the file it comes from when that is another one, a value by what it stands for.
- `--config` completes directories and the `rbm.toml` files inside them.
- `rbm submodule status` and `remove` offer the registered directories, and `add` the directories below the workspace, as they would be typed from here.
- Where a command has subcommands, its options stand beside them, as Cargo lists them: `rbm set <Tab>` gives `completion` and every option of `set`.

| Shell | Works after install                |
| ----- | ---------------------------------- |
| bash  | Immediately, on the next Tab       |
| zsh   | A new zsh session, or `exec zsh`   |
| fish  | A new fish session, or `exec fish` |

Where a shell does not look by itself, `rbm` adds a small managed block to the
startup file of each installed shell and removes it again on uninstall:

| Shell | Startup file                      | The block arranges                               |
| ----- | --------------------------------- | ------------------------------------------------ |
| bash  | `~/.bashrc` and `~/.bash_profile` | `~/.local/bin` on `PATH` (user install)          |
| zsh   | `~/.zshenv`                       | `PATH`, and the completion directory on `$fpath` |
| fish  | `~/.config/fish/config.fish`      | `PATH` (user install)                            |

The files can also be managed by hand, under `rbm set completion`:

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

## Exit codes

| Code  | When                                                             |
| ----- | ---------------------------------------------------------------- |
| `0`   | It worked, or there was nothing to do                            |
| `2`   | The command line was wrong, as `clap` reports it                 |
| `101` | rbm could not do it; the error says what, and often what to do   |

`rbm status --long` and `rbm logs` run `systemctl` and `journalctl` as they
are, and exit with their status.

## Install

### Install script

```bash
curl -fsSL https://raw.githubusercontent.com/unnc-aim/rbm/main/scripts/install.sh | bash
```

The installer asks which scope to use and defaults to a system-wide install
under `/usr/local`. It downloads the latest release for the current platform,
verifies it against `SHA256SUMS`, installs the binary together with its shell
completions, and is safe to rerun. The same command works on Linux, on macOS
with Apple Silicon, and on macOS with Intel.

| Option             | Effect                                                 |
| ------------------ | ------------------------------------------------------ |
| `--system`         | Install for all users under `/usr/local` (default)     |
| `--user`           | Install for the current user under `~/.local`          |
| `--no-completions` | Skip the shell completion files                        |
| `--no-modify-rc`   | Never edit shell startup files                         |
| `--shell SHELL`    | Configure only this shell: `bash`, `zsh`, or `fish`    |
| `--version TAG`    | Install a specific release, for example `v0.1.0`       |
| `--root DIR`       | Stage everything under `DIR` instead of the real root  |
| `--yes`            | Accept the defaults without prompting                  |
| `--dry-run`        | Print the planned steps without changing anything      |

`--shell` may be repeated; by default every installed shell is configured.
Set `RBM_RELEASES_URL` to install from a GitHub mirror.

On macOS the script runs with the bash 3.2 that ships with the system, and it
installs for zsh, the default login shell, without any extra setup.

### Distribution packages

Every release carries `.deb`, `.rpm`, `.apk` and Arch Linux packages for
`x86_64` and `aarch64`. They install `rbm` to `/usr/bin` with the completion
files at the conventional paths of that distribution.

```bash
sudo apt install ./rbm_0.1.0-1_amd64.deb
```

### Compatibility

| System                                     | `x86_64` | `aarch64` | How it is checked                                     |
| ------------------------------------------ | -------- | --------- | ----------------------------------------------------- |
| Ubuntu 22.04, Ubuntu 24.04, Debian 12      | Yes      | Yes       | Package and installer run in a container per release  |
| Fedora 41, Rocky Linux 9, openSUSE Leap 15 | Yes      | Yes       | Package and installer run in a container per release  |
| Arch Linux, Alpine 3.21                    | Yes      | Yes       | Package and installer run in a container per release  |
| macOS 11 and later                         | Yes      | Yes       | Installer run on Mac runners when a release is built  |

The Linux binaries are static, so no particular glibc version is required.
Services need systemd, so they run on Linux only; on macOS the binary
installs and completes, and has nothing to manage.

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

`rbm` asks the installed zsh and fish where they look for completion files, so
shells installed by Homebrew or MacPorts work as well as the system ones.

## Uninstall

An install made by `install.sh` is removed by the `uninstall.sh` shipped in the
same release archive. Packages are removed by the package manager.

```bash
./uninstall.sh            # detects the scope of the existing install
sudo apt remove rbm
```

## Development

```bash
cargo build
cargo test                # unit and integration tests
cargo clippy --all-targets -- -D warnings
cargo fmt --all --check
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --document-private-items   # links in the docs
shellcheck scripts/*.sh
```

The integration tests run the installed hooks in the real shells of the
machine: bash always, and zsh and fish when they are installed.

`scripts/verify-install.sh <binary>` installs a build into a temporary home as a
plain user, checks that a new shell finds `rbm` and completes with it, and
uninstalls again. It runs on Linux and macOS and touches nothing outside the
temporary directory. Set `RBM_TEST_BASH` to run the installers with another
bash, such as a build of Apple's bash 3.2.

### Layout

A directory is one part of the program, named by what it does: its `mod.rs`
lists what is inside and holds what the modules share, and a directory that
outgrows a handful of files is split again by role.

```text
src/
├── main.rs                      the executable
├── lib.rs
└── cli/
    ├── mod.rs                   run, and dispatch to a group
    ├── color.rs, shell.rs, style.rs, context.rs, error.rs   what Cargo's output looks like
    ├── test_support.rs
    ├── args/                    the command line
    ├── completions/             the dynamic completion, and `set completion`
    │   ├── mod.rs               run
    │   ├── engine/              answers a request
    │   │   ├── matching.rs      loose matches, ranked
    │   │   ├── scripts.rs       what the shells load
    │   │   └── values.rs        the services of the nearest rbm.toml
    │   └── install/             where the files go, and the startup hooks
    │       ├── paths/           the directories each shell searches
    │       └── startup/         the block rbm keeps in a startup file
    └── ros/                     the service commands
        ├── mod.rs               run
        ├── commands/            one file per command, and what they share
        │   ├── mod.rs           dispatch; which file a command works on; how it gets to root
        │   ├── init/            with legacy.rs, for the file of the earlier tool
        │   ├── add.rs           the wizard over the packages of a workspace
        │   ├── units.rs         install, apply, update, uninstall, prune
        │   ├── lifecycle.rs     start, stop, restart, enable, disable
        │   ├── status.rs, logs.rs, list.rs
        │   ├── submodule/         status, add and remove
        │   └── set/
        ├── config/              rbm.toml: what it says, the nearest one, and editing it in place
        ├── deploy/              the unit files, and systemd brought in line with them
        │   ├── mod.rs           install, apply, update, uninstall and prune, step by step
        │   ├── unit.rs          a service as a unit file
        │   ├── registry.rs      which units on the machine are rbm's
        │   └── systemd.rs       the calls to systemctl and journalctl
        ├── inspect/             distro.rs, the ROS installations; introspect.rs, the packages
        └── terminal/            prompt.rs asks on the terminal; diff.rs shows what changed
```

Tests sit at the end of the file they test while they are short. Past about 200
lines, or when the module is a directory, they move beside the code as
`tests.rs` next to its `mod.rs`. The integration tests under `tests/` are one
file per subject, with what they share in `tests/support/`.

| Path                             | Purpose                                                 |
| -------------------------------- | ------------------------------------------------------- |
| `scripts/install.sh`             | Installer for Linux and macOS                           |
| `scripts/release-stage.sh`       | Builds one platform into `dist/`                        |
| `scripts/release-package.sh`     | Builds the distribution packages from `dist/`           |
| `scripts/verify-install.sh`      | Installs a build as a user and completes in real shells |
| `scripts/verify-packages.sh`     | Installs and checks a release inside a container        |
| `scripts/verify-completion.sh`   | Presses Tab in bash, zsh and fish and checks the result |
| `scripts/verify-in-docker.sh`    | Runs the above on one distribution                      |
| `packaging/nfpm.yaml`            | Package metadata for deb, rpm, apk and Arch Linux       |

### Adding a command

Add a variant to `Commands` in `src/cli/args/mod.rs` and a branch to the
dispatch in `src/cli/ros/commands/mod.rs`, then write the command in a file of
its own under `src/cli/ros/commands/`. A command reads its arguments and
reports; what it does belongs next to what the others do, in `config/`,
`deploy/`, `inspect/` or `terminal/`. Use the `Shell` for output: status and
diagnostics go to stderr, results go to stdout. Report progress with `status`,
remarks with `note`, and failures through `CliError`, which takes a `help` line
whenever there is something to do instead. `Scope` goes on every command that
works on a file, and `Switches` on the ones that ask or change something, so
that each help page lists only what the command takes.

Dynamic values, such as service names read from the workspace configuration, are
completed by attaching a custom completer to the argument:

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

Push a tag, or run the **Release** workflow with a version such as `0.1.0`.
The workflow bumps `Cargo.toml` and `Cargo.lock`, commits the bump to the
branch it ran on, tags `v0.1.0`, and publishes:

1. Builds `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`,
   `aarch64-apple-darwin` and `x86_64-apple-darwin`, each with its `install.sh`
   tarball, and runs the installer on the build machine
1. Packages `.deb`, `.rpm`, `.apk` and Arch Linux archives
1. Installs them in Ubuntu, Debian, Fedora, Rocky Linux, Arch Linux, openSUSE
   and Alpine containers and checks that completion works in bash, zsh and fish
1. Publishes the GitHub Release with `SHA256SUMS`

A release stops before publishing if any check fails, and rerunning a failed
release resumes it.

The container checks can also be run locally:

```bash
scripts/release-stage.sh x86_64-unknown-linux-musl linux-x64
scripts/release-package.sh                      # needs nfpm on PATH
scripts/verify-in-docker.sh ubuntu              # also: ubuntu22 debian fedora rocky arch opensuse alpine
```

## License

Apache-2.0
