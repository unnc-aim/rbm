# Migrating from ROS2 Systemd Manager

`rbm` is the second generation of [ROS2 Systemd Manager](https://github.com/hnrobert/ros2-systemd-manager). The first one got the main thing right, and `rbm` keeps it: one declarative file per workspace that becomes ordinary systemd units, which `systemctl status` explains on their own, and the `init`, `add` and `set` commands to write that file.

This guide is about ROS2 Systemd Manager 0.3.0 and the `rbm` of December 2026. It starts with where that design ran out of road, each point with what `rbm` does instead, and goes on to how a workspace moves over, key by key. `rbm` reads no `ros2_services.yaml` and converts none: moving over is done by hand, in the time the old file has services.

## Table of contents

- [Migrating from ROS2 Systemd Manager](#migrating-from-ros2-systemd-manager)
   - [In short](#in-short)
   - [Why there is `rbm`](#why-there-is-rbm)
      - [The record of what was installed lived outside the unit files](#the-record-of-what-was-installed-lived-outside-the-unit-files)
      - [Nothing could be previewed, and nothing could be done to one service](#nothing-could-be-previewed-and-nothing-could-be-done-to-one-service)
      - [Root was all or nothing](#root-was-all-or-nothing)
      - [The file was bound to one machine](#the-file-was-bound-to-one-machine)
      - [A workspace was a key in one file](#a-workspace-was-a-key-in-one-file)
      - [A generated Makefile that went stale](#a-generated-makefile-that-went-stale)
      - [The wizard needed a built workspace, and knew ROS 2 only](#the-wizard-needed-a-built-workspace-and-knew-ros-2-only)
      - [Nothing built the package a service runs](#nothing-built-the-package-a-service-runs)
      - [One variable, raw lines and two booleans](#one-variable-raw-lines-and-two-booleans)
      - [`set` changed the whole machine for one shell](#set-changed-the-whole-machine-for-one-shell)
      - [Errors were Python's](#errors-were-pythons)
      - [A Python package that root had to import](#a-python-package-that-root-had-to-import)
   - [Migrating, step by step](#migrating-step-by-step)
      - [1. Take the old services down](#1-take-the-old-services-down)
      - [2. Write `rbm.toml`](#2-write-rbmtoml)
      - [3. Deploy and check](#3-deploy-and-check)
      - [4. Remove what the old tool left](#4-remove-what-the-old-tool-left)
   - [Key by key](#key-by-key)
      - [The file](#the-file)
      - [Defaults](#defaults)
      - [A service](#a-service)
      - [Commands](#commands)
      - [One workspace, both files](#one-workspace-both-files)
   - [What has not changed](#what-has-not-changed)

## In short

`rbm` takes over none of the units ROS2 Systemd Manager wrote, so they go first. Moving a workspace over is four things:

1. Take the old services down, with the old tool while it is still installed.
2. Write an `rbm.toml` for the workspace, with `rbm init`, `rbm add`, and what the old file says.
3. Deploy it with `rbm apply`.
4. Remove what the old tool left behind.

The commands are in [Migrating, step by step](#migrating-step-by-step). What was wrong, and what is different, comes first, for whoever wants to know what they are moving to. How `rbm` is installed is in the [README](../../README.md#installation).

## Why there is `rbm`

Each point takes the old tool first, then what `rbm` does about it.

### The record of what was installed lived outside the unit files

ROS2 Systemd Manager kept a copy of every unit it wrote, with an MD5 sum and a note of the file it came from, under `~/.config/ros2-systemd-manager/previous-update/`; as it ran as root, that was usually under `/root`. That record, not the unit file, was what `update` and `--global` went by, and what a unit on disk was compared with. Whatever broke the link between the two was lost on the tool:

- A unit the record knew nothing about was left alone. Units from before the record existed were never removed as stale, as the old README warned.
- A workspace that was moved or deleted left its units running: `--global` went only through the config files still there, so nothing in the tool stopped or removed them again. `systemctl` by hand could.
- Two projects that gave a service the same `unit_name` overwrote each other's unit file without a word, since nothing compared one config with another.

In `rbm` there is no record. A unit file says in its first line which `rbm.toml` it came from, and carries a checksum of the rest in its last, so the unit directory is all the bookkeeping there is:

```ini
# Managed by rbm from <the rbm.toml it came from>
[Unit]
…
# rbm checksum: <checksum of the rest>
```

- `update` finds what it deployed before by reading the unit directory.
- `rbm prune` stops, disables and removes the units whose `rbm.toml` is gone, after a directory was moved or deleted; `--dry-run` lists them first.
- `rbm status --machine` and `rbm list --machine` show every unit `rbm` manages on the machine, grouped by the file it came from.
- A unit that was edited by hand since `rbm` wrote it, that another `rbm.toml` still claims, or that `rbm` did not write at all is shown as a diff first, and replaced only on a yes, which `--force` gives.

See [File tracking and safety](../../README.md#file-tracking-and-safety).

### Nothing could be previewed, and nothing could be done to one service

`--dry-run` existed for `set` alone. `install`, `apply`, `update` and `uninstall` wrote into `/etc/systemd/system` as they went, and each took the whole file. `-w KEY` narrowed one to a single workspace, and such a run put off removing stale units until a full one. So a change to one service meant `update` for all of them, and `update` stops every unit it deployed before it starts them again.

In `rbm`, `--dry-run` is on every command that deploys, and the four of them take service names:

```bash
rbm update --dry-run              # lists the steps; a dry run needs no root
rbm update chassis                # that service alone: stopped, written, started
rbm apply foxglove-bridge         # started, though `start = "manual"`
rbm uninstall vision
```

The names complete on Tab, with or without `.service`. A whole-workspace `update` stops what it deployed before in `rbm` too; naming the services is the way around that.

### Root was all or nothing

`install`, `apply`, `update` and `uninstall` began with a check that ended the program: `Please run this script with sudo/root privileges.` So `sudo` went in front of each of them, or the command ran twice. As root, the tool ran whatever the YAML in the current directory said, whoever owned the file.

In `rbm`:

- No `sudo` goes in front. Typed in a terminal, a command that deploys asks for the password itself and goes on. From a script, where nobody could answer, it stops and says to rerun it with `sudo`, unless `SUDO_ASKPASS` names a program to ask with.
- The password is asked for only once what needs no root is done, so a wrong file or a wrong name is told first. A `--dry-run` changes nothing and needs no root at all, and neither does a command that finds its work done: `prune` with nothing to prune, `install` with every unit file in place already, `apply` with every service as its file wants it, `uninstall` with nothing installed, or `start` with its kind when every service is as asked already.
- `logs` and `status --long` read the journal of the machine, which only root and the group `systemd-journal` may: where this account may not, the password is asked for the same way, instead of a hint from `journalctl` and no lines.
- A config file, or a shell startup file, that only root may write is written as root too: the password is asked for before the first question.
- A file counts only when root, or the user who typed the command, owns it: nobody can put a service in a shared directory and wait for root to run it, as the old tool let them.
- Each command ends with a code a script can read: `2` for a wrong command line, `101` when `rbm` could not do it, `130` when a question was cancelled.

### The file was bound to one machine

`runtime` was a required section, and its `user`, `group` and `home` named one account three times over. `init` filled them in from the account that ran it, and the `path` of the workspace from the current directory. A file written on a laptop did not work on the robot as it was: it named another account, another home, and a directory that was not there. And `user` left out did not mean the account that deployed: the services ran as `root`, which was the fallback. `shell` was `/bin/bash` with `source`, whatever the account's own shell was.

In `rbm` a file names no account. Without `user`, `group` and `home` the services run as whoever deploys the file, in that account's group and home, so one `rbm.toml` works for whoever deploys it. The shell is the login shell of the account, and the line of a unit is written in its dialect: `source` for Bash, Zsh and Fish, `.` for a POSIX shell such as `sh`; whatever the shell, the command itself runs in Bash.

A service runs where its `rbm.toml` is: `WorkingDirectory=` is its directory, and a relative path in `source_scripts` starts there. The file sits at the root of the workspace and can be committed with it.

### A workspace was a key in one file

Several workspaces meant one YAML with a `workspaces` entry each, kept somewhere above them all, or one YAML per directory. The first had to be pointed at with `--config` from wherever it was, with `-w KEY` to pick one. The second could be acted on together only by `-g`, which knew the directories it had recorded under `/root`, and only while their file was still there. A workspace below another one was nothing special.

In `rbm` every workspace has an `rbm.toml` of its own at its root, and every command works on the nearest one: the one in the current directory, or in the nearest directory above it. A workspace registers the directories below it that have a file of their own, at any depth:

```toml
submodules = ["perception", "src/driver_ws"]
```

From there a command covers its own services and those of every registered workspace, recursively. From inside one of them it covers that workspace and what it registers. A service of any of them can be named from both places, and `rbm status` shows the whole family. `rbm submodule` lists what is registered, registers and removes. See [Submodules](../../README.md#submodules).

### A generated Makefile that went stale

`init` wrote a `Makefile` and a `ros2-systemd-manager.mk` into the workspace, and every later `apply`, `update`, `uninstall` or `add` wrote the `.mk` again and made sure the `Makefile` of the project included it. The `.mk` held the unit names as they were at that moment: edit the YAML, and `make start`, `make stop` and `make status` went by the old list until `update` or `make makefile` had run. There was no `status` or `logs` command without it. Completion existed for Bash alone, as a script installed once.

`rbm` generates no Makefile. The commands take the services by name, and `rbm status` lists every service of the workspace with its state, `MISSING` for one that is in the file and not installed. Completion is dynamic: on every Tab the installed script asks `rbm` for the candidates, so services, commands and options complete without regenerating any file, in bash, zsh and fish. See [Shell completion](../../README.md#shell-completion).

### The wizard needed a built workspace, and knew ROS 2 only

`add` asked the ROS command line everything, each time through a new shell that sourced the workspace first. Until `colcon build` had run there was no `install/setup.bash`, and the wizard stopped at `Workspace setup script not found … Is the workspace built?`. It offered only the packages installed under the workspace: one that came with ROS, `foxglove_bridge` above all, was refused as `not installed in a selected workspace`, and had to be written by hand. It knew `ros2 launch` and `ros2 run` alone.

`rbm add` looks past the script that is missing, with a warning, into the ones that are there, so it works before the first build. With `--external` it offers what the source scripts bring in from outside the workspace, the packages that came with ROS first of all, and writes such a service with `source_scripts` of its own, so that it does not depend on the workspace being built. The packages and their executables are read from the filesystem the way ROS reads them, in the environment a service gets; of the ROS command line only `ros2 launch --show-args` is asked, and what the scripts bring in is kept for a minute, so that only the first Tab waits for ROS. ROS 1 is found the same way, and `roslaunch` and `rosrun` services run on a machine with Noetic, as far as the compatibility table of the README says. See [Adding services interactively](../../README.md#adding-services-interactively-rbm-add).

### Nothing built the package a service runs

After a change to a package, `colcon build --packages-select` went by hand: into the workspace, with the name of the package behind the service looked up.

`rbm build` finds the package from the service's command and builds it where the service runs:

```bash
rbm build chassis                              # the package the service runs, with --packages-select
rbm build chassis vision -- --symlink-install  # as many as named; what follows -- goes to colcon
rbm build                                      # every workspace of the tree, whole
```

`rbm set build` sets the defaults of `colcon build` for a user or for the machine, in the file colcon reads. See [Building](../../README.md#building-rbm-build).

### One variable, raw lines and two booleans

The only variable a config could set was `ROS_DOMAIN_ID`, per workspace. Any other, `RMW_IMPLEMENTATION` or `ROS_LOCALHOST_ONLY` for the services, meant an `Environment=` line in `service_options` on every service that needed it. `service_options` was a list of loose lines, read by nobody until systemd loaded the unit: a setting systemd does not know is dropped by it, with a line in the journal.

`explicit_start` and `explicit_stop` were two booleans, which with `enable` made eight combinations. The old README and its example file disagreed on one of them, whether `explicit_start` keeps a service from starting on boot; it does. And `-a` meant "include those services" to `apply` and "every package" to `add`.

In `rbm`, `environment` holds the variables of every service in `[default]`, and those of one service on its own table:

```toml
[default]
environment = { ROS_DOMAIN_ID = 42, RMW_IMPLEMENTATION = "rmw_fastrtps_cpp", ROS_LOCALHOST_ONLY = 1 }
```

A long one is written a key on a line, `environment.ROS_DOMAIN_ID = 42`, which reads the same: the way `rbm init` writes it, and one that an editor checking TOML 1.0 takes without a word.

`options` is a table, a `Key = value` line each, each setting once. Three keys say one thing each: `start = "manual"` is started only when named, and not on boot; `stop = "manual"` is left running by `apply`, `update` and `uninstall`; `enable = false` starts on demand only. `--all` means the one thing to every command that takes it, and `add` has `--all-packages` of its own.

### `set` changed the whole machine for one shell

`set` was for the terminals where `ros2 topic list` runs, and needed root for it. It wrote into the startup files of two homes at once, that of the user who ran `sudo` and that of `root`, creating whichever of `.bashrc`, `.bash_profile`, `.zshrc` and `.profile` was missing, and always into `/etc/profile` and `/etc/environment`. Fish had no file in the list, so a fish shell got nothing. Its `--dry-run` looked into `/root` as well, and for a plain user ended in a traceback.

```text
[INFO] Dry run — no files will be changed.
[INFO] Files `set` would update:
  [create ] /home/alice/.bashrc
           append: export ROS_DOMAIN_ID=42  # modified by alice on 2026-12-20 11:02:03 using ros2-systemd-manager
  [create ] /home/alice/.bash_profile
           append: export ROS_DOMAIN_ID=42  # modified by alice on 2026-12-20 11:02:03 using ros2-systemd-manager
  …
```

In `rbm`, `set` runs as the user. It writes the startup files of the shells that are installed, or whose file is there already: `~/.bashrc`, `~/.bash_profile` or `~/.profile`, `~/.zshrc` and `~/.config/fish/config.fish`. `/etc/profile` and `/etc/environment` are written only with `--global`, as root. An assignment a file already has is changed where it is, never duplicated, and the rest goes into one block of `rbm`'s at the end of the file. See [ROS DDS environment](../../README.md#ros-dds-environment-rbm-set).

### Errors were Python's

A misspelt key was not an error. The YAML was read as a plain mapping, so `explicit_stopp: true` or `depends_onn:` had no effect, and the service was deployed as if nothing stood there. A key that was missing ended the run with `Missing configuration field: 'path'`, with neither file nor line, followed by the whole help text, as after every failed call of `systemctl`. A YAML that did not parse, or a file that could not be read, ended in a traceback.

`rbm` refuses a file where it is wrong, with its line and column:

```text
error: /home/alice/robot_ws/rbm.toml:4:1: unknown field `explicit_stopp`, expected one of `name`, `command`, `description`, `requires`, `options`, `user`, `group`, `home`, `source_scripts`, `environment`, `restart`, `restart_sec`, `start`, `stop`, `enable`

  |
4 | explicit_stopp = true
  | ^^^^^^^^^^^^^^
```

A service that `requires` one the file does not define is refused the same way when the file is read, not when the units are written. An error ends with what to do instead whenever there is something to do.

### A Python package that root had to import

ROS2 Systemd Manager is a Python package: Python 3.9 or later, pip, PyYAML, `questionary` and `ruamel.yaml`. Its README installs it with `sudo pip install`, since root has to import it to deploy. Ubuntu 24.04 and Debian 12 refuse that for their interpreter (`externally-managed-environment`), and `pip install --user` puts it where `sudo` does not find it: the Python of root does not see the packages of another user. `upgrade` ran pip again, as root.

`rbm` is one static binary with no interpreter behind it: the [installer script](../../README.md#installation), or a `.deb`, `.rpm`, `.apk` or Arch Linux package, for `x86_64` and `aarch64`. Updating it is running the installer again, or the package manager's.

## Migrating, step by step

### 1. Take the old services down

This comes before `rbm apply`. `rbm` knows a unit by the first line it wrote, so an old unit under another name keeps running beside the new one, with every node twice on the domain. Under the same name `rbm` shows the unit as a diff and asks `Replace it?`, since it was not written by `rbm`.

With the old tool still installed, in the directory of every `ros2_services.yaml`:

```bash
sudo ros2-systemd-manager uninstall -a
```

`-a` takes the services with `explicit_stop: true` as well; without it they are kept. A unit edited by hand is asked about, unless `-f` is given.

Without the old tool, by hand, with the `unit_name` of every service in the file:

```bash
sudo systemctl disable --now ros2-driver.service ros2-foxglove-bridge.service ros2-chassis.service
sudo rm /etc/systemd/system/ros2-driver.service /etc/systemd/system/ros2-foxglove-bridge.service /etc/systemd/system/ros2-chassis.service
sudo systemctl daemon-reload
sudo systemctl reset-failed
```

Units whose YAML is gone are still named in the record of the old tool, `/root/.config/ros2-systemd-manager/previous-update/`: the files there that end in neither `.md5` nor `.origin` are the unit names, and the `.origin` next to each says which YAML it came from. Those the wizard wrote start with `ros2-`, so `systemctl list-units --all 'ros2-*'` finds most of them.

### 2. Write `rbm.toml`

In the root of the workspace:

```bash
cd ~/robot_ws
rbm init
```

That writes an `rbm.toml` with notes, a commented example of each kind of service, and `[default]` filled in from the ROS installation and the `ROS_DOMAIN_ID` of the shell. The services go in by hand from `ros2_services.yaml`, by the tables under [Key by key](#key-by-key), or with `rbm add`, which asks the same questions as before, after offering to take every default of a package, or of every package that follows, and to run several launch files of one package as a service each. `rbm apply --dry-run` then lists the units `rbm` would write and start, and names any unit in place that `rbm` did not write.

### 3. Deploy and check

```bash
rbm apply
rbm status
```

A service is `<name>.service`. The old `unit_name` can be kept as it was, `ros2-foxglove-bridge`, or shortened to `foxglove-bridge`: the unit is then `foxglove-bridge.service` on the machine, and both spellings name it on the command line.

### 4. Remove what the old tool left

- `ros2-systemd-manager.mk`, and in `Makefile` the two lines it added, `include ros2-systemd-manager.mk` and `# Auto-added by ros2_systemd_manager: include generated targets`. A `Makefile` that is only those can go as well.
- `ros2_services.yaml`, once everything runs from `rbm.toml`. `rbm` does not read it.
- The record and the archive of the old tool, `/root/.config/ros2-systemd-manager/`, once its units are gone.
- Its Bash completion: `ros2-systemd-manager set --completion off`, run as the user it was installed for, or delete `~/.local/share/bash-completion/completions/ros2-systemd-manager.bash`.
- The lines its `set` wrote: `rbm set --domain-id 42` rewrites them where they are, for the user, and `rbm set --global` those in `/etc/profile` and `/etc/environment`, without their note of who changed them. The comment `# ROS DDS environment (managed by ros2-systemd-manager)` above such lines stays in the file; delete it by hand.
- The package: `pip uninstall ros2-systemd-manager`, with `sudo` for an install made with it and without for one made with `--user`.

## Key by key

`rbm.toml` is TOML: a table for each part instead of indentation, and a `[[services]]` table per service. The old key is on the left, what `rbm` has instead on the right.

### The file

| ROS2 Systemd Manager                                                   | `rbm`                                                                                                                                                                            |
| ---------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ros2_services.yaml`, in the current directory or named by `--config`  | `rbm.toml` at the root of the workspace; the nearest one is found from any directory below it                                                                                    |
| `workspaces.<key>.path`, absolute and required                         | nothing: a service runs where its `rbm.toml` is                                                                                                                                  |
| `workspaces.<key>`, picked with `-w KEY`                               | one `rbm.toml` per workspace; the command runs in that directory                                                                                                                 |
| `-g`, `--global`: every directory the tool had recorded                | `submodules`: the directories below a workspace that have a file of their own. Side by side rather than below, workspaces stay apart, and `rbm status --machine` shows them all  |
| `systemd.unit_dir`, `systemd.wanted_by`                                | `[systemd] unit_dir`, `wanted_by`                                                                                                                                                |
| `actions.default_action`                                               | nothing: every command names its action                                                                                                                                          |
| `makefile`, and the generated `Makefile`                               | nothing                                                                                                                                                                          |

### Defaults

| ROS2 Systemd Manager                              | `rbm`                                                                                                                                  |
| ------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| `runtime.user`, `group`, `home`                   | `[default] user`, `group`, `home`; left out, whoever deploys the file, in that account's group and home                                |
| `runtime.shell`                                   | `[default] shell`; left out, the login shell of the account, when that is Bash, Zsh, a POSIX shell or Fish, and `/bin/bash` otherwise  |
| `runtime.restart`, `restart_sec`                  | `[default] restart`, `restart_sec`; on a service as well                                                                               |
| `workspaces.<key>.setup_script`, `setup_scripts`  | `[default] source_scripts`, a list; a relative path starts at the directory of the `rbm.toml`                                          |
| `workspaces.<key>.ros_domain_id`                  | `ROS_DOMAIN_ID` in the `environment` of `[default]`                                                                                    |
| nothing                                           | `[default] environment`: any variable, for every service                                                                               |

### A service

| ROS2 Systemd Manager                          | `rbm`                                                                           |
| --------------------------------------------- | ------------------------------------------------------------------------------- |
| `unit_name: ros2-foo.service`                 | `name = "foo"`: the unit is `<name>.service`, named with or without the suffix  |
| `launch_command`                              | `command`                                                                       |
| `description`                                 | `description`                                                                   |
| `depends_on`, with unit names                 | `requires`, with the names as written, `foo` or `foo.service`                   |
| `service_options`, a list of lines            | `options`, a table: `{ Key = "value" }`                                         |
| `use_root: true`                              | `user = "root"`                                                                 |
| `enable`                                      | `enable`                                                                        |
| `explicit_start: true`                        | `start = "manual"`                                                              |
| `explicit_stop: true`                         | `stop = "manual"`                                                               |
| `setup_script`, `setup_scripts` of a service  | `source_scripts` of the service, in place of the list of `[default]`            |
| nothing                                       | `environment`, `restart` and `restart_sec` of a service                         |

### Commands

A service is named by its unit or without the suffix, and several can be named.

| ROS2 Systemd Manager                                  | `rbm`                                                                                                          |
| ----------------------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| `ros2-systemd-manager init`                           | `rbm init`: writes `rbm.toml` only, and no Makefile                                                            |
| `sudo ros2-systemd-manager install`, `make install`   | `rbm install [SERVICE…]`                                                                                       |
| `apply`                                               | `rbm apply [SERVICE…]`                                                                                         |
| `update`                                              | `rbm update [SERVICE…]`                                                                                        |
| `uninstall`                                           | `rbm uninstall [SERVICE…]`                                                                                     |
| `make start`, `stop`, `restart`, `enable`, `disable`  | `rbm start`, `stop`, `restart`, `enable`, `disable`, each with `[SERVICE…]`                                    |
| `make start-<unit>` and the rest                      | `rbm start <name>`: a service is named, not a make target                                                      |
| `make status`, `status-<unit>`, `status-long`         | `rbm status`, `rbm status <name>`, `--long`                                                                    |
| `make logs`, `logs-recent`                            | `rbm logs`, `rbm logs --recent`, `--lines N`                                                                   |
| `list`, `list --global`                               | `rbm list`, `rbm list --machine`                                                                               |
| `-w KEY`                                              | run the command in that workspace                                                                              |
| `-a`, `--all`                                         | `--all` on the commands that deploy, `--all-packages` on `add`                                                 |
| `-g`, `--global`                                      | `submodules`, and `--machine` to see every unit. In `rbm`, `--global` names `/etc/rbm/rbm.toml`                |
| `-f`, `--force`                                       | `--force`                                                                                                      |
| `-n`, `--dry-run`, on `set` only                      | `--dry-run`, on every command that deploys and on `set`                                                        |
| `add [TARGET]`, `-u`                                  | `rbm add [TARGET]`, `-u`, and `--external` (`-e`) for packages from outside                                    |
| `set -d`, `-r`, `-l`                                  | `rbm set --domain-id`, `--rmw`, `--localhost-only`. In `rbm`, `-d` is `--dry-run`, and `-r` belongs to `logs`  |
| `set --completion on`, `completion bash`              | `rbm set completion install`, `rbm set completion generate bash`; zsh and fish as well                         |
| `makefile`                                            | nothing                                                                                                        |
| `upgrade`                                             | `install.sh` again, or the package manager                                                                     |
| nothing                                               | `rbm build`, `rbm set build`, `rbm prune`, `rbm submodule`                                                     |

### One workspace, both files

The same three services as ROS2 Systemd Manager wrote them, and as `rbm` has them. The `rbm.toml` lies in `/home/alice/robot_ws`; the other file could lie anywhere.

```yaml
systemd:
  unit_dir: /etc/systemd/system
  wanted_by: multi-user.target

runtime:
  user: alice
  group: alice
  home: /home/alice
  shell: /bin/bash
  restart: on-failure
  restart_sec: 3

workspaces:
  robot_ws:
    path: /home/alice/robot_ws
    setup_scripts: [/opt/ros/jazzy/setup.bash, install/setup.bash]
    ros_domain_id: 42
    services:
      - unit_name: ros2-driver.service
        launch_command: ros2 launch robot_bringup bringup.launch.py

      - unit_name: ros2-foxglove-bridge.service
        description: ROS2 Foxglove Bridge
        explicit_stop: true
        setup_script: /opt/ros/jazzy/setup.bash
        launch_command: ros2 launch foxglove_bridge foxglove_bridge_launch.xml

      - unit_name: ros2-chassis.service
        description: ROS2 Infantry Chassis Controller
        depends_on: [ros2-driver.service]
        explicit_start: true
        enable: false
        launch_command: ros2 launch infantry_controller infantry_chassis.launch.py
```

```toml
[systemd]
unit_dir = "/etc/systemd/system"
wanted_by = "multi-user.target"

[default]
restart = "on-failure"
restart_sec = 3
source_scripts = ["/opt/ros/jazzy/setup.bash", "install/setup.bash"]
environment = { ROS_DOMAIN_ID = 42 }

[[services]]
name = "driver"
command = "ros2 launch robot_bringup bringup.launch.py"

[[services]]
name = "foxglove-bridge"
description = "ROS2 Foxglove Bridge"
stop = "manual"
source_scripts = ["/opt/ros/jazzy/setup.bash"]
command = "ros2 launch foxglove_bridge foxglove_bridge_launch.xml"

[[services]]
name = "chassis"
description = "ROS2 Infantry Chassis Controller"
requires = ["driver"]
start = "manual"
enable = false
command = "ros2 launch infantry_controller infantry_chassis.launch.py"
```

What went: `path`, since the file is in the workspace; `user`, `group`, `home` and `shell`, since the account that deploys is the one to run them; the `ros2-` of the names, which was the wizard's habit. Everything else is the same key under the name it has in the tables above.

## What has not changed

- The units are ordinary files in `/etc/systemd/system`, unless `unit_dir` says otherwise, with the same `[Unit]`, `[Service]` and `[Install]` sections: `network-online.target` wanted and ordered after, `Requires=` and `After=` for dependencies, `Restart=` and `RestartSec=`. Those of `rbm` have a first and a last line more.
- `Requires=` and `After=` order the start of processes, not the readiness of nodes. A service that needs a driver to be up, not only started, waits for it itself, as before.
- `update` of a whole workspace stops what it deployed before it applies.
- A service whose source script is missing is skipped with a warning, and the others are still installed.
- The commands are named as before, `init`, `add`, `set`, `install`, `apply`, `update`, `uninstall` and `list`, and `set` takes the same three variables with the same defaults.
- Use trusted commands only: they run as the account the service names, and as `root` when it says so.
