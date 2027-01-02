# rbm.toml

The reference of the file: what a workspace declares, and what rbm makes of it. What the commands do is in [the README](../README.md); the keys are here.

**Sections:** `submodules`, `[systemd]` or `[launchd]`, `[apply]`, `[default]`, `[[services]]`. A file has one manager, named by its section; with neither section, it is for the manager of the machine it is on: systemd on Linux and launchd on macOS.

## `systemd` — where the units go

| Key          | Default                | What it says                                    |
| ------------ | ---------------------- | ----------------------------------------------- |
| `unit_dir`   | `/etc/systemd/system`  | Where the unit files go                         |
| `wanted_by`  | `multi-user.target`    | The target that brings the services up at boot  |

## `launchd` — where the plists go

| Key          | Default                   | What it says                                        |
| ------------ | ------------------------- | --------------------------------------------------- |
| `plist_dir`  | `/Library/LaunchDaemons`  | Where the plists go                                 |
| `log_dir`    | `/Library/Logs/rbm`       | Where each service writes its log, as `<name>.log`  |

Under launchd, `restart` and `restart_sec` are written as `KeepAlive` and `ThrottleInterval`, with `always`, `on-failure` and `never` the policies; `requires` sets the order in which `rbm apply` starts the services; and a service takes no `options` and no `unit` keys, as launchd has no settings to pass on: one that needs capabilities runs as root.

## `apply` — what apply waits for

How `rbm apply` makes sure that what it started is still up. After the last service is started, started again after a build stopped it for `--build`, or restarted with a unit file written again or after `rbm apply --build`, rbm waits and then asks the service manager once: a service that is active then stayed up, and one that is not is reported with how it ended, as `exited with status 3, restarting`. `rbm apply` exits with 101 where any did not.

| Key           | Default | What it says                                                                           |
| ------------- | ------- | -------------------------------------------------------------------------------------- |
| `confirm_sec` | `2`     | How long to wait before a service that was started counts as up; `0` waits for nothing |

`rbm apply --wait SEC` sets the wait for one run. A service that starts only on demand is not waited for unless it is named, a dry run waits for nothing, and `rbm add --apply` waits as `rbm apply` does.

## `default` — what every service takes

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

## `submodules` — the workspaces below

Directories below this one that have an `rbm.toml` of their own, at any depth. The commands run here cover their services too. See [Submodules](../README.md#submodules).

## Service entries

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

### On-demand and keep-running services

- **`start = "manual"`** — "start this on demand." The unit is written, but `apply`, `start`, `enable` and `restart` leave it out, and it does not start on boot. Bring it up with `rbm start <name>`, or include it with `--all`.
- **`stop = "manual"`** — "keep this running." `stop`, `disable`, `apply` and `uninstall` leave it running unless its configuration changed. To stop it anyway, name it or pass `--all`.
- **`enable = false`** — started, but not on boot.

## `healthcheck` — what makes a service healthy

A service is up when the service manager says so, and healthy when what its `healthcheck` says is there: `rbm apply` waits for it, and `rbm status` and `rbm doctor` say whether it is. The `healthcheck` is written inside the `[[services]]` table, as dotted keys or as one inline table; a `[services.healthcheck]` table of its own reads the same. Without it, nothing is said of the health of a service.

| Key            | Default | What it says                                              |
| -------------- | ------- | --------------------------------------------------------- |
| `test`         | needed  | The one command of the check, as a list: `["PORT", 8765]` |
| `interval`     | `10s`   | How often the check runs                                  |
| `timeout`      | `5s`    | How long one run of it may take                           |
| `retries`      | `3`     | Runs failed in a row before the service is unhealthy      |
| `start_period` | `0s`    | A failed run this long after a start does not count       |

A duration is whole seconds in `h`, `m` and `s`, as `30s`, `5m` or `1m30s`, at most `24h`; `interval` and `timeout` are at least `1s`.

### The commands

The first word of `test` names the command, in capitals, and the rest are its arguments, as `["ROS2-TOPIC", "/joint_states"]`: a command of ROS is the ROS, a hyphen and what it asks.

| Command                                | Passes when                                                                                                                                 |
| -------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| `CMD`, a program and its arguments     | It exits with `0`: it runs after the `source_scripts` of the service, in its user, directory and environment, with the arguments as written |
| `CMD-SHELL`, one line                  | The shell of the service reads it, and it exits with `0`                                                                                    |
| `LOG`, a line                          | The service wrote a line with it since it was started                                                                                       |
| `PORT`, a port                         | A port answers: a number for this machine, or `"HOST:PORT"`                                                                                 |
| `URL`, an address                      | An http address answers `200` to `399`, as `"http://localhost:8080/health"`; `https` is left to a `CMD` with curl                           |
| `ROS1-NODE`, `ROS2-NODE`, a name       | A node of that name is up                                                                                                                   |
| `ROS1-TOPIC`, `ROS2-TOPIC`, a name     | A message of the topic comes, read with `ros2 topic echo -n1` or `rostopic echo -n1`                                                        |
| `ROS1-SERVICE`, `ROS2-SERVICE`, a name | A service of that name is there                                                                                                             |
| `ROS2-ACTION`, a name                  | An action of that name is there                                                                                                             |

The commands of ROS ask the ROS 1 or the ROS 2 graph in the environment of the service, as its command runs, in the ROS its `source_scripts` set up; ROS 1 has no `ACTION`. A command that names nothing, an `https` address and a port out of its range are refused when the file is read, with the place of the word.

`test` takes one command. Where several make a service healthy, one `CMD-SHELL` line joins them:

```toml
healthcheck.test = ["CMD-SHELL", "curl -sf http://localhost:8765/health && ros2 topic echo -n1 /joint_states"]
```

`rbm status` says why a check fails: `the check fails: port 8765 is closed`.

## Example TOML configuration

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
# What makes it healthy: `rbm status` shows where its check stands, and `rbm apply`
# waits for it to become healthy.
healthcheck.test = ["PORT", 8765]
healthcheck.start_period = "10s"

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

The example shows where the units go, shared `[default]` settings, `requires` ordering, `options` for capabilities and CPU affinity, `unit.After` for an order of one's own, `stop = "manual"`, `start = "manual"`, `enable = false`, `source_scripts` of a service's own, `healthcheck`, `ROS_DOMAIN_ID` DDS isolation, `submodules`, and the demo nodes, which need nothing but a `name`, a `command` and a `description`.
