#!/usr/bin/env python3
"""The terminal images of the README, drawn from what rbm really prints.

    screenshots.py [NAME…]

Each image is rbm running in a container that looks like the machine of the
README: host `robot`, user `ros`, ROS 2 Jazzy, a terminal. systemd is not
running there, so a stand-in answers for `systemctl`, as it would after
`rbm apply`, and for `journalctl`. A viewer that takes the whole terminal,
`rbm logs`, is drawn on a terminal of its own, as its rows stand after the
services wrote their lines, and is left with `q`. With no NAME every image is
drawn again, into docs/screenshots/. Needs Docker and Pillow; the binary is
target/debug/rbm and the font is Ubuntu Sans Mono, the default of the terminal
on Ubuntu, unless RBM_BINARY and RBM_FONT_DIR say otherwise.

Under every diagram of the README and ARCHITECTURE.md there is a terminal of
its own, with the commands the diagram stands for, typed into a shell of that
machine and kept as the terminal stood, the rows that scrolled out first. NAME
may be such a diagram (apply, completion, install, ...): its terminal goes to
docs/diagrams/<slug>-terminal.png, where scripts/diagrams/pair.py joins it
under the diagram. A command that needs root is typed as ros, and sudo asks
for the password, `ros`. Where a release is installed or looked for, an index
in the container serves dist/ under the names of GitHub, over https.
"""
import fcntl
import os
import pty
import re
import select
import shutil
import signal
import struct
import subprocess
import sys
import termios
import time
from dataclasses import dataclass, field
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "docs/screenshots"
DIAGRAMS = ROOT / "docs/diagrams"
# Docker, as a snap here, sees nothing under /tmp.
SCRATCH = ROOT / "target/screenshots"
BINARY = Path(os.environ.get("RBM_BINARY") or ROOT / "target/debug/rbm")
FONT_DIR = os.environ.get("RBM_FONT_DIR")
UBUNTU, JAZZY = "ubuntu:24.04", "ros:jazzy-ros-base"
# The same two with sudo, which asks ros for the password and hands the
# stand-ins of systemd on to root; the first has zsh, curl and python3 too.
# Built from scripts/Dockerfile.screenshots when they are not there.
SHELLS, JAZZY_SUDO = "rbm-screenshot-shells", "rbm-screenshot-jazzy"
DOCKERFILE = ROOT / "scripts/Dockerfile.screenshots"
# The names of GitHub that the installer of the README and a release come
# from. In the container both lead to an index of dist/, over https with a
# certificate of its own that the container is given to trust, so that the
# line typed is the one of the README.
GITHUB, RAW = "github.com", "raw.githubusercontent.com"
INSTALL = f"curl -fsSL https://{RAW}/unnc-aim/rbm/main/scripts/install.sh | bash"

# The accounts of the machine of the README, ros in the group that may use
# sudo, and the password of ros, `ros`, which sudo asks for.
PASSWD = "".join(("root:x:0:0:root:/root:/bin/bash\n",
                  "ros:x:1000:1000:ROS,,,:/home/ros:/bin/bash\n"))
GROUP = "".join(("root:x:0:\n", "sudo:x:27:ros\n", "ros:x:1000:\n"))
# The hash of that password as `openssl passwd -6` makes it, with a salt of
# its own so that the files staged are the same each time.
HASH = subprocess.run(["openssl", "passwd", "-6", "-salt", "DIusS0QYf7YTFMdn", "-stdin"],
                      input="ros", capture_output=True, text=True, check=True).stdout.strip()
SHADOW = "".join(("root:*:20000:0:99999:7:::\n", f"ros:{HASH}:20000:0:99999:7:::\n"))

# The example configuration of the README, without its submodules, as the
# machine of the images has no workspace below this one.
ROBOT_WS = """\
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
# Sourced before a command runs; a relative path starts at the workspace.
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
description = "ROS2 Simple Open EtherCAT Master Bringup"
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
description = "TongjiSuperPower/sp_vision_25 Auto Aim"
options.CPUAffinity = "1 2 3"  # Example of setting CPU affinity for a service

# The demo nodes of ROS 2: as simple as a service gets.
[[services]]
name = "talker"
command = "ros2 run demo_nodes_cpp talker"
description = "ROS 2 demo: publishes Hello World"

[[services]]
name = "listener"
command = "ros2 run demo_nodes_cpp listener"
description = "ROS 2 demo: hears what the talker says"
"""
# The same without the two demo nodes, for `apply`: with them, the line that
# enables the services for boot grows too wide for the image.
ROBOT_WS_EXAMPLE = ROBOT_WS.split("# The demo nodes", 1)[0]
# The same with what makes three services healthy: the bridge, which answers
# on its port; the EtherCAT master, up long before its bus is, and unhealthy
# where it says so itself; and the vision node, just started. Their
# descriptions are short, so that the table of `rbm status` has room for
# what fails.
ROBOT_WS_HEALTH = ROBOT_WS_EXAMPLE.replace(
    'source_scripts = ["/opt/ros/jazzy/setup.bash"]\n',
    'source_scripts = ["/opt/ros/jazzy/setup.bash"]\n'
    "\n"
    "# What makes it healthy, as Docker's HEALTHCHECK has it: `rbm status` shows\n"
    "# where its checks stand, and `rbm apply` waits for it to become healthy.\n"
    "[services.health]\n"
    "start_period_sec = 10\n"
    "\n"
    "[[services.health.checks]]\n"
    "port = 8765\n").replace(
    'options.AmbientCapabilities = "CAP_NET_RAW CAP_NET_ADMIN"\n',
    'options.AmbientCapabilities = "CAP_NET_RAW CAP_NET_ADMIN"\n'
    "\n"
    "[services.health]\n"
    "start_period_sec = 30\n"
    "\n"
    "[[services.health.checks]]\n"
    'log = "bus state"\n'
    "\n"
    "[[services.health.checks]]\n"
    'log_unhealthy = "OP failed"\n').replace(
    'options.CPUAffinity = "1 2 3"  # Example of setting CPU affinity for a service\n',
    'options.CPUAffinity = "1 2 3"  # Example of setting CPU affinity for a service\n'
    "\n"
    "[services.health]\n"
    "\n"
    "[[services.health.checks]]\n"
    "port = 9100\n").replace(
    'description = "ROS2 Foxglove Bridge"', 'description = "Foxglove bridge"').replace(
    'description = "ROS2 Simple Open EtherCAT Master Bringup"', 'description = "EtherCAT master"').replace(
    'description = "TongjiSuperPower/sp_vision_25 Auto Aim"', 'description = "Vision auto aim"')
# The same before any service was added, for the wizard.
ROBOT_WS_BARE = ROBOT_WS.split("# Example of a service that:", 1)[0]

SETUP = """\
# generated by colcon
COLCON_CURRENT_PREFIX="$(builtin cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$COLCON_CURRENT_PREFIX/local_setup.bash"
"""
# What `colcon build` leaves of the three packages the wizard offers, with
# the paths of the machine: the index marker of each, a launch file for two,
# and the executables of the demo nodes.
INSTALLED = """\
export AMENT_PREFIX_PATH="/home/ros/robot_ws/install/foxglove_bridge:/home/ros/robot_ws/install/soem_bringup:/home/ros/robot_ws/install/demo_nodes_py:$AMENT_PREFIX_PATH"
export PATH="/home/ros/robot_ws/install/bin:$PATH"
"""
PACKAGES = {
    "install/demo_nodes_py/share/ament_index/resource_index/packages/demo_nodes_py": "",
    "install/demo_nodes_py/lib/demo_nodes_py/talker": "#!/bin/sh\nexec ros2 run demo_nodes_py talker\n",
    "install/demo_nodes_py/lib/demo_nodes_py/listener": "#!/bin/sh\nexec ros2 run demo_nodes_py listener\n",
    "install/foxglove_bridge/share/ament_index/resource_index/packages/foxglove_bridge": "",
    "install/foxglove_bridge/share/foxglove_bridge/launch/foxglove_bridge_launch.xml":
        '<launch>\n  <node pkg="foxglove_bridge" exec="foxglove_bridge"/>\n</launch>\n',
    "install/soem_bringup/share/ament_index/resource_index/packages/soem_bringup": "",
    "install/soem_bringup/share/soem_bringup/launch/bringup.launch.py":
        "import launch\nimport launch_ros.actions\n\n\ndef generate_launch_description():\n"
        "    return launch.LaunchDescription([launch_ros.actions.Node(package='soem_bringup', executable='soem_bringup')])\n",
}
MODULES = {
    "rbm.toml": 'submodules = ["perception", "nowhere/deep", "broken"]\n\n'
                '[[services]]\nname = "base"\ncommand = "a"\n',
    "perception/rbm.toml": 'submodules = ["src/driver_ws"]\n\n'
                           '[[services]]\nname = "vision"\ncommand = "b"\n\n'
                           '[[services]]\nname = "detection"\ncommand = "c"\n',
    "perception/src/driver_ws/rbm.toml":
        '[[services]]\nname = "driver"\ncommand = "d"\n',
    "broken/rbm.toml": "submodules = [\n",
}
# The tree of the scopes diagram, from the home directory: the root
# registers a workspace beside it and one two directories down, which
# registers one below it in turn.
SCOPES = {
    "/robot_ws/rbm.toml": 'submodules = ["perception", "src/driver_ws"]\n\n'
                          '[[services]]\nname = "base"\ncommand = "ros2 launch base_bringup base.launch.py"\n',
    "/robot_ws/perception/rbm.toml": '[[services]]\nname = "vision"\ncommand = "ros2 launch vision_bringup vision.launch.py"\n\n'
                                     '[[services]]\nname = "detection"\ncommand = "ros2 run detection detect"\n',
    "/robot_ws/src/driver_ws/rbm.toml": 'submodules = ["hw_ws"]\n\n'
                                        '[[services]]\nname = "driver-node"\ncommand = "ros2 run driver driver_node"\n',
    "/robot_ws/src/driver_ws/hw_ws/rbm.toml": '[[services]]\nname = "hw"\ncommand = "ros2 run hw hw_node"\n',
}
WORKSPACES = {
    "robot": {"rbm.toml": ROBOT_WS, "install/setup.bash": SETUP},
    "example": {"rbm.toml": ROBOT_WS_EXAMPLE, "install/setup.bash": SETUP},
    "health": {"rbm.toml": ROBOT_WS_HEALTH, "install/setup.bash": SETUP},
    "bare": {"rbm.toml": ROBOT_WS_BARE, "install/setup.bash": INSTALLED, **PACKAGES},
    "modules": MODULES,
    "scopes": SCOPES,
}

# Answers `show` for the units of robot_ws as systemd would have them some time
# after `rbm apply`: soem-bringup failed, listener not installed yet, and so
# `not-found`; anything else is `not-found` too. Each entry is one line: the
# unit, its description, its states, how long it has been up in seconds, how
# often systemd started it again, and how its last run ended. Does nothing for
# the rest. A file at /fake/units, where there is one, holds entries in the
# place of these, or more beside them.
SYSTEMCTL = """\
#!/usr/bin/env bash
set -euo pipefail
verb="${1:-}"
shift || true
units=()
while (($#)); do
  if [[ "$1" == -- ]]; then
    shift
    units=("$@")
    break
  fi
  shift
done
[[ "$verb" == show ]] || exit 0
# The clock systemd times uptime from is that of the machine, in microseconds.
now=$(awk '{ printf "%d", $1 * 1000000 }' /proc/uptime)
known=(
  "foxglove-bridge.service|ROS2 Foxglove Bridge|active|running|enabled|11040|0|success|0|0"
  "soem-bringup.service|ROS2 Simple Open EtherCAT Master Bringup|failed|failed|enabled|0|2|exit-code|1|1"
  "infantry-chassis.service|ROS2 Infantry Chassis Controller|inactive|dead|disabled|0|0|success|0|0"
  "sp-vision-autoaim.service|TongjiSuperPower/sp_vision_25 Auto Aim|active|running|enabled|176400|0|success|0|0"
  "talker.service|ROS 2 demo: publishes Hello World|active|running|enabled|312|0|success|0|0"
)
if [[ -r /fake/units ]]; then
  while IFS= read -r entry; do
    [[ -n "$entry" ]] || continue
    replaced=false
    for index in "${!known[@]}"; do
      if [[ "${known[$index]%%|*}" == "${entry%%|*}" ]]; then
        known[$index]="$entry"
        replaced=true
      fi
    done
    $replaced || known+=("$entry")
  done < /fake/units
fi
first=1
for unit in "${units[@]}"; do
  ((first)) || echo
  first=0
  echo "Id=$unit"
  for entry in "${known[@]}"; do
    IFS='|' read -r name description active sub file up restarts result code status <<<"$entry"
    [[ "$name" == "$unit" ]] || continue
    echo "Description=$description"
    echo "LoadState=loaded"
    echo "ActiveState=$active"
    echo "SubState=$sub"
    echo "UnitFileState=$file"
    echo "NRestarts=$restarts"
    echo "ActiveEnterTimestampMonotonic=$((now - up * 1000000))"
    echo "Result=$result"
    echo "ExecMainCode=$code"
    echo "ExecMainStatus=$status"
    continue 2
  done
  echo "Description=$unit"
  echo "LoadState=not-found"
  echo "ActiveState=inactive"
  echo "SubState=dead"
  echo "UnitFileState="
  echo "NRestarts=0"
  echo "ActiveEnterTimestampMonotonic=0"
  echo "Result=success"
  echo "ExecMainCode=0"
  echo "ExecMainStatus=0"
done
"""
# The units of the lifecycle diagram, one service in each state: the vision
# node is started again by systemd after a failure, and the rest as above.
UNITS_LIFECYCLE = (
    "sp-vision-autoaim.service|TongjiSuperPower/sp_vision_25 Auto Aim|activating|auto-restart|enabled|0|3|exit-code|1|1",
)
# The units of the health diagram: the EtherCAT master runs, 4 s short of
# the start period of the vision node. Their descriptions are those of the
# file, short, so that the table has room for what fails.
UNITS_HEALTH = (
    "soem-bringup.service|EtherCAT master|active|running|enabled|11040|0|success|0|0",
    "sp-vision-autoaim.service|Vision auto aim|active|running|enabled|4|0|success|0|0",
    "infantry-chassis.service|ROS2 Infantry Chassis Controller|inactive|dead|disabled|0|0|success|0|0",
    "foxglove-bridge.service|Foxglove bridge|active|running|enabled|11040|0|success|0|0",
)
# The units of the scopes tree, long after `rbm apply` there.
UNITS_SCOPES = (
    "base.service|base|active|running|enabled|11040|0|success|0|0",
    "vision.service|vision|active|running|enabled|11040|0|success|0|0",
    "detection.service|detection|active|running|enabled|11040|0|success|0|0",
    "driver-node.service|driver-node|active|running|enabled|11040|0|success|0|0",
    "hw.service|hw|active|running|enabled|11040|0|success|0|0",
)
# The units of the example file as `rbm apply` leaves them when all goes
# well: two seconds after the start.
UNITS_APPLIED = (
    "foxglove-bridge.service|ROS2 Foxglove Bridge|active|running|enabled|2|0|success|0|0",
    "soem-bringup.service|ROS2 Simple Open EtherCAT Master Bringup|active|running|enabled|2|0|success|0|0",
    "infantry-chassis.service|ROS2 Infantry Chassis Controller|inactive|dead|disabled|0|0|success|0|0",
    "sp-vision-autoaim.service|TongjiSuperPower/sp_vision_25 Auto Aim|active|running|enabled|2|0|success|0|0",
)

# The entries of the journal that `rbm logs` and a `log` check read, as
# `journalctl` prints them: with --output=json as the viewer has them, with
# --output=cat as a check has them, the units and the pattern asked for. The
# viewer is followed, so nothing more comes until it is left.
JOURNALCTL = """\
#!/usr/bin/env bash
set -u
base=1798539342000000
entries=(
  "foxglove-bridge.service|6|980000|[INFO] [foxglove_bridge]: WebSocket server listening at ws://0.0.0.0:8765"
  "foxglove-bridge.service|6|981200|[INFO] [rosbridge_tcp]: Rosbridge WebSocket server started at port 9090"
  "sp-vision-autoaim.service|6|1500000|[INFO] [sp_vision]: camera reader opened: /dev/video0 at 1280x720, 60 fps"
  "soem-bringup.service|6|2100000|[INFO] [soem_bringup]: ethercat master started on eth0, cycle 1 ms"
  "soem-bringup.service|4|2600000|[WARN] [soem_bringup]: slave 1 (EL5202) is in PREOP with a working counter of 0, so the state is asked for again at the next cycle until the bus settles"
  "sp-vision-autoaim.service|6|3300000|[INFO] [armor_detector]: 2 armors tracked, latency 4.1 ms"
  "soem-bringup.service|3|4100000|[ERROR] [soem_bringup]: slave 2 (EL7031): SAFEOP -> OP failed after 3 attempts, drive stepped down"
  "foxglove-bridge.service|6|5000000|[INFO] [foxglove_bridge]: client 192.168.1.23 subscribed to 14 topics"
  "sp-vision-autoaim.service|6|5900000|[INFO] [auto_aim]: aiming at armor 1, yaw 0.42 rad, pitch -0.11 rad"
  "sp-vision-autoaim.service|6|6700000|[INFO] [armor_detector]: no armor in sight for 12 frames"
  "soem-bringup.service|6|7500000|[INFO] [soem_bringup]: bus state 8, 2 slaves, 64 bytes of process data"
  "foxglove-bridge.service|6|8200000|[INFO] [foxglove_bridge]: client 192.168.1.23 sent 4 diagnostics, all kept"
)
units=() pattern="" output="" follow=false
while (($#)); do
  case "$1" in
    --unit=*) units+=("${1#--unit=}") ;;
    --grep=*) pattern="${1#--grep=}" ;;
    --output=*) output="${1#--output=}" ;;
    --follow) follow=true ;;
  esac
  shift
done
first=1
for entry in "${entries[@]}"; do
  IFS='|' read -r name priority offset message <<<"$entry"
  if ((${#units[@]})); then
    asked=false
    for unit in "${units[@]}"; do
      [[ "$name" != "$unit" ]] || asked=true
    done
    $asked || continue
  fi
  [[ -z "$pattern" || "$message" =~ $pattern ]] || continue
  ((first)) || echo
  first=0
  if [[ "$output" == cat ]]; then
    printf '%s\\n' "$message"
  else
    printf '{"__REALTIME_TIMESTAMP":"%s","PRIORITY":"%s","_SYSTEMD_UNIT":"%s","MESSAGE":"%s"}\\n' \
      "$((base + offset))" "$priority" "$name" "$message"
  fi
done
# Following: what comes next is waited for. Nothing found is what journalctl
# says with exit 1, and nothing on stderr.
if $follow && ((first == 0)); then sleep 1000; fi
((first == 0))
"""

# The releases of dist/ as GitHub serves them, for a terminal that installs
# rbm or looks for a newer one: `latest` leads to the tag given, a tag has
# its tarball and SHA256SUMS, the feed names the pre-releases given, the
# newest first, and the installer is where raw.githubusercontent.com has it.
# It answers on https, as both names lead to it in the container.
INDEX_SERVER = """\
#!/usr/bin/env python3
import http.server
import os
import ssl
import sys

root, latest, *pre = sys.argv[1:]
entry = ('<entry>\\n<id>tag:github.com,2008:Repository/1/{tag}</id>\\n'
         '<link rel="alternate" type="text/html" '
         'href="https://github.com/unnc-aim/rbm/releases/tag/{tag}"/>\\n'
         '<title>rbm {tag}</title>\\n</entry>\\n')


class Releases(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        asked = self.path.split('?')[0]
        # Both names lead here: the installer is had under the path of
        # raw.githubusercontent.com, the releases under that of github.com.
        for prefix in ('/unnc-aim/rbm/main', '/unnc-aim/rbm'):
            if asked.startswith(prefix + '/'):
                asked = asked[len(prefix):]
                break
        if asked == '/releases/latest':
            self.send_response(302)
            self.send_header('Location', '/unnc-aim/rbm/releases/tag/' + latest)
            self.end_headers()
        elif asked.startswith('/releases/tag/'):
            self.send_response(200)
            self.send_header('Content-Type', 'text/html')
            self.end_headers()
            self.wfile.write(b'<html><body>rbm</body></html>\\n')
        elif asked == '/releases.atom':
            self.send_response(200)
            self.send_header('Content-Type', 'application/atom+xml')
            self.end_headers()
            self.wfile.write(''.join(entry.format(tag=tag) for tag in pre).encode())
        else:
            self.path = asked
            super().do_GET()

    def log_message(self, *arguments):
        pass


os.chdir(root)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain('/fake/index/cert.pem', '/fake/index/key.pem')
server = http.server.ThreadingHTTPServer(('127.0.0.1', 443), Releases)
server.socket = context.wrap_socket(server.socket, server_side=True)
server.serve_forever()
"""

# The prompts of the shells, colored as Ubuntu's bash shows them, and zsh
# made to ask rbm for what Tab offers.
BASHRC = """\
PS1='\\[\\e[01;32m\\]\\u@\\h\\e[00m:\\[\\e[01;34m\\]\\w\\e[00m\\]\\$ '
"""
BASHRC_ROS = """\
source /opt/ros/jazzy/setup.bash
""" + BASHRC
ZSHRC = """\
PROMPT=$'%{\\e[01;32m%}%n@%m%{\\e[00m%}:%{\\e[01;34m%}%~%{\\e[00m%}$ '
autoload -Uz compinit && compinit
zstyle ':completion:*' menu select
"""
# What `rbm set ros2` left in the .bashrc of ros before: the block it finds
# again next time.
SET_BLOCK = """
# >>> rbm ROS environment >>>
export ROS_DOMAIN_ID=42
export RMW_IMPLEMENTATION=rmw_cyclonedds_cpp
export ROS_LOCALHOST_ONLY=1
# <<< rbm ROS environment <<<
"""


class Machine:
    """What a screenshot and a terminal of a diagram share: the machine of
    the images, a container with the home of ros in a directory of it, where
    rbm runs.

    The files of the directory are those of one of WORKSPACES, keyed by
    `workspace`; `none` gives an empty directory.
    """

    directory: str
    # Whether root runs the command, as after the password a command that
    # deploys asks for: the unit files go into /etc.
    root: bool = False

    @property
    def path(self):
        """The directory as the prompt of ros shows it: ~ for the home itself."""
        return "~" + ("/" + self.directory if self.directory else "")

    @property
    def title(self):
        return ("root" if self.root else "ros") + "@robot: " + self.where

    @property
    def where(self):
        """The directory as the prompt of a shell shows it: ros sees the
        home as ~, root the path of ros's directory, or its own home."""
        if not self.root:
            return self.path
        return "/home/ros/" + self.directory if self.directory else "~"

    @property
    def directory_in(self):
        """The directory of the machine the shell starts in."""
        if self.root and not self.directory:
            return "/root"
        return "/home/ros" + ("/" + self.directory if self.directory else "")


@dataclass
class Shot(Machine):
    """A command of rbm, run in one directory of the home directory, with
    what it printed drawn under the prompt that started it."""

    name: str
    image: str
    directory: str
    arguments: str
    root: bool = False
    workspace: str = "robot"
    # A viewer that takes the whole terminal, shown as it stands once the
    # services wrote their lines, over the prompt that started it.
    screen: bool = False

    @property
    def prompt(self):
        """The line the command was typed on, colored as bash shows it."""
        command = "rbm " + self.arguments
        user, path, reset = "\x1b[01;32m", "\x1b[01;34m", "\x1b[00m"
        return f"{user}ros@robot{reset}:{path}{self.path}{reset}$ {command}\n"


@dataclass
class Demo(Machine):
    """The terminal under a diagram: a shell of the machine where the
    commands the diagram stands for are typed.

    A step that is a line is typed, Enter is pressed and the prompt is
    waited for; where sudo asks for the password of ros on the way, it is
    typed. Otherwise it is a tuple: ("type", text) types without Enter,
    ("key", name) presses a key of KEYS, ("until", text) waits for text on
    the terminal, ("prompt",) waits for the prompt, and ("sleep", seconds)
    lets what comes arrive.
    """

    slug: str
    image: str
    directory: str
    steps: list
    root: bool = False
    workspace: str = "robot"
    shell: str = "bash"
    # Whether rbm is in the container already, at /usr/local/bin: the
    # installer puts it there itself where it is False.
    installed: bool = True
    # The states of the units in the place of those the stand-in starts with.
    units: tuple = ()
    # What runs beside the shell: a listener a check asks for, the index.
    beside: list = field(default_factory=list)
    # The tag `latest` leads to in the index, and the pre-releases of its
    # feed, newest first; no index where it is None.
    index: str | None = None
    feed: tuple = ()
    # Lines at the end of the .bashrc of ros, as `rbm set` left them.
    bashrc: str = ""
    # Whether zsh finds rbm's completion, installed as ros would.
    completion: bool = False


DEMOS = [
    Demo("overview", JAZZY_SUDO, "robot_ws", ["rbm apply", "rbm status"], workspace="example",
         units=UNITS_APPLIED),
    Demo("install", SHELLS, "", [
        ("type", INSTALL), ("key", "enter"),
        ("until", "Proceed? [Y/n]"), ("sleep", 0.6), "y",
    ], root=True, workspace="none", installed=False, index="v0.1.2",
        beside=[["python3", "/fake/index/serve.py", "/fake/www", "v0.1.2"]]),
    Demo("scopes", SHELLS, "robot_ws/src/driver_ws/hw_ws", ["rbm list", "rbm restart driver-node"],
         workspace="scopes", units=UNITS_SCOPES),
    Demo("add", JAZZY, "robot_ws", [("type", "rbm add"), ("key", "enter"), ("until", "Packages to add"), ("sleep", 1.0)],
         workspace="bare"),
    Demo("apply", JAZZY_SUDO, "robot_ws", ["rbm apply"], workspace="example"),
    Demo("health", JAZZY, "robot_ws", ["rbm status"], workspace="health", units=UNITS_HEALTH,
         beside=[["python3", "-m", "http.server", "8765", "--bind", "127.0.0.1", "--directory", "/usr/share/doc"]]),
    Demo("lifecycle", UBUNTU, "robot_ws", ["rbm status"], units=UNITS_LIFECYCLE),
    Demo("completion", SHELLS, "robot_ws", [("type", "rbm restart "), ("key", "tab"), ("sleep", 0.5), ("key", "tab")],
         shell="zsh", completion=True),
    Demo("set", SHELLS, "robot_ws", [("type", "rbm set"), ("key", "enter"), ("until", "colcon build"), ("sleep", 1.0)],
         bashrc=SET_BLOCK),
    Demo("elevation", JAZZY_SUDO, "robot_ws", ["rbm apply", "rbm apply"], workspace="example",
         units=UNITS_APPLIED),
    Demo("layers", JAZZY_SUDO, "robot_ws", ["rbm install --verbose"], workspace="example", root=True,
         units=UNITS_APPLIED),
    Demo("release", SHELLS, "robot_ws", ["rbm upgrade --beta --dry-run", "rbm upgrade --dry-run"],
         index="v0.1.3", feed=("v0.1.3-beta.45", "v0.1.3-beta.44"),
        beside=[["python3", "/fake/index/serve.py", "/fake/www", "v0.1.3", "v0.1.3-beta.45", "v0.1.3-beta.44"]]),
]


SHOTS = [
    Shot("status", UBUNTU, "robot_ws", "status"),
    Shot("logs", UBUNTU, "robot_ws", "logs", workspace="example", screen=True),
    Shot("init", JAZZY, "robot_ws", "init", workspace="none"),
    Shot("no-config", UBUNTU, "", "list", workspace="none"),
    Shot("submodule", UBUNTU, "modules_ws", "submodule", workspace="modules"),
]

# The look of the terminal: the palette of VS Code. Everything is drawn
# twice as large as it is shown, so that it stays sharp where pixels are fine.
THEME = {
    "background": "#1e1e1e",
    "foreground": "#cccccc",
    "black": "#666666",
    "red": "#cd3131",
    "green": "#0dbc79",
    "yellow": "#e5e510",
    "blue": "#2472c8",
    "magenta": "#bc3fbc",
    "cyan": "#11a8cd",
    "white": "#e5e5e5",
    "bright_black": "#666666",
    "bright_red": "#f14c4c",
    "bright_green": "#23d18b",
    "bright_yellow": "#f5f543",
    "bright_blue": "#3b8eea",
    "bright_magenta": "#d670d6",
    "bright_cyan": "#29b8db",
    "bright_white": "#ffffff",
}
BASIC = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"]
WHITE, BLACK = (255, 255, 255), (0, 0, 0)
DOTS = ("#ff5f57", "#febc2e", "#28c840")
# The font of GNOME Terminal on Ubuntu, at the size it starts with: 13
# points, which are 17 pixels on a screen of 96 dots an inch.
FAMILY = "Ubuntu Sans Mono"
SCALE = 2
# How a window is drawn: the font in pixels and the height of a line, the
# padding around the text (left, top, right, bottom), the margin around the
# window (left, top, right, bottom), where a shadow lies, the title bar's
# height and the size of its text, the radius of the corners, the dots of the
# title bar, their distance and their radius, and the width of the window,
# which is that of the text when it is None.
LOOK = {"size": 17, "line": 21, "padding": (20, 16, 20, 18), "margin": (12, 12, 12, 30),
        "title": 36, "title_size": 13, "radius": 10, "dot": 20, "dot_radius": 6, "width": None}
# The terminal under a diagram is as wide as the diagram less its margins,
# as pair.py joins it, with a smaller font, so that a table fits in it.
DEMO_LOOK = {"size": 13, "line": 17, "padding": (16, 8, 16, 12), "margin": (0, 0, 0, 0),
             "title": 28, "title_size": 11, "radius": 8, "dot": 14, "dot_radius": 5, "width": 912}
# The terminal a viewer is drawn on, in rows and columns: the status line of
# `rbm logs` names every service of the example, which takes 120 columns.
SCREEN = (17, 124)
# The terminal of a diagram: as many rows as a terminal opens with, and as
# many columns as its window has room for at the font of DEMO_LOOK.
DEMO_SCREEN = (24, 120)
PLAIN = {"fg": None, "bg": None, "bold": False, "dim": False, "reverse": False}
CSI = re.compile("\x1b\\[[0-9;?]*[A-Za-z]")
KEYS = {"tab": b"\t", "enter": b"\r", "down": b"\x1b[B", "up": b"\x1b[A", "esc": b"\x1b",
        "space": b" ", "ctrl-c": b"\x03"}
# How long nothing may come after a line was typed, and a key pressed.
SETTLE = 1.0
# How sudo asks for the password on the machine of the terminal images.
ASKING = b"[sudo] password for ros: "


def image(name):
    """The image by its name, built from the Dockerfile where it is one of
    the two of the terminal images and is not there."""
    if name not in (SHELLS, JAZZY_SUDO):
        return name
    built = subprocess.run(["docker", "image", "inspect", name], capture_output=True, check=False)
    if built.returncode:
        stage = "shells" if name == SHELLS else "jazzy"
        subprocess.run(["docker", "build", "-q", "--target", stage, "-t", name,
                        "-f", str(DOCKERFILE), str(DOCKERFILE.parent)], check=True)
    return name


def stage(machine):
    """What the container mounts: a home directory, the accounts, the stand-ins.

    Returns the directory all of it is in.
    """
    place = SCRATCH / (getattr(machine, "slug", None) or machine.name)
    shutil.rmtree(place, ignore_errors=True)
    (place / "etc").mkdir(parents=True)
    (place / "etc/passwd").write_text(PASSWD)
    (place / "etc/group").write_text(GROUP)
    for name, stand_in in (("systemctl", SYSTEMCTL), ("journalctl", JOURNALCTL)):
        (place / name).write_text(stand_in)
        (place / name).chmod(0o755)
    workspace = place / "home/ros" / machine.directory
    workspace.mkdir(parents=True)
    for path, text in WORKSPACES.get(machine.workspace, {}).items():
        # A path from the home directory, with a slash in front, is for a
        # demo that runs in a workspace below the one the files belong to.
        target = (place / "home/ros" / path.lstrip("/")) if path.startswith("/") else (workspace / path)
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)
        if path.endswith(("talker", "listener")):
            target.chmod(0o755)
    if isinstance(machine, Shot):
        return place
    (place / "etc/shadow").write_text(SHADOW)
    home = place / "home/ros"
    (home / ".bashrc").write_text((BASHRC_ROS if machine.image.startswith("ros:") else BASHRC) + machine.bashrc)
    # What sudo leaves after the first password of ros: without it, Ubuntu's
    # bash says on every start how to run a command as root.
    (home / ".sudo_as_admin_successful").touch()
    (place / "root").mkdir()
    (place / "root/.bashrc").write_text(BASHRC)
    if machine.units:
        (place / "units").write_text("".join(line + "\n" for line in machine.units))
    if machine.completion:
        (home / ".zshrc").write_text(ZSHRC)
        subprocess.run(["docker", "run", "--rm", *docker(machine, place), "rbm", "set", "completion",
                        "install", "--user", "--shell", "zsh"], capture_output=True, check=True)
    if machine.index:
        (place / "index").mkdir()
        (place / "index/serve.py").write_text(INDEX_SERVER)
        # The certificate of the index, for both names of GitHub, good for two days.
        subprocess.run(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1",
                        "-nodes", "-days", "2", "-subj", f"/CN={GITHUB}",
                        "-addext", f"subjectAltName=DNS:{GITHUB},DNS:{RAW}",
                        "-addext", "basicConstraints=critical,CA:TRUE",
                        "-keyout", str(place / "index/key.pem"), "-out", str(place / "index/cert.pem")],
                       capture_output=True, check=True)
        (place / "www/scripts").mkdir(parents=True)
        shutil.copy(ROOT / "scripts/install.sh", place / "www/scripts/install.sh")
        releases = place / "www/releases/download" / machine.index
        releases.mkdir(parents=True)
        tarball = next((ROOT / "dist").glob("rbm-v*.tar.gz"))
        shutil.copy(tarball, releases)
        digest = subprocess.run(["sha256sum", str(tarball)], capture_output=True, text=True, check=True).stdout
        (releases / "SHA256SUMS").write_text(f"{digest.split()[0]}  {tarball.name}\n")
    return place


def volumes(machine, place):
    """The directories and files the container mounts: the home of ros, the
    accounts, the stand-ins on the PATH, where a command finds `systemctl`
    and `journalctl`, and rbm where the installer puts it."""
    mounts = [(place / "home/ros", "/home/ros", ""),
              (place / "etc/passwd", "/etc/passwd", "ro"),
              (place / "etc/group", "/etc/group", "ro"),
              (place / "systemctl", "/usr/local/bin/systemctl", "ro"),
              (place / "journalctl", "/usr/local/bin/journalctl", "ro")]
    for own, there in (("etc/shadow", "/etc/shadow"), ("units", "/fake/units"),
                       ("www", "/fake/www"), ("index", "/fake/index"), ("root/.bashrc", "/root/.bashrc")):
        if (place / own).exists():
            mounts.append((place / own, there, "ro"))
    if getattr(machine, "installed", True):
        mounts.append((BINARY, "/usr/local/bin/rbm", "ro"))
    return [part for here, there, mode in mounts
            for part in ("-v", f"{here}:{there}" + (":" + mode if mode else ""))]


def settings(machine):
    """Where the command runs and what it is told: the terminal and the
    language."""
    return ["-w", machine.directory_in, "-e", "TERM=xterm-256color", "-e", "LANG=C.UTF-8"]


def hosts(machine):
    """What `docker run` is given so that the names of GitHub lead to the
    index in the container, where there is one."""
    if not getattr(machine, "index", None):
        return []
    return [part for name in (GITHUB, RAW) for part in ("--add-host", f"{name}:127.0.0.1")]


def docker(machine, place):
    """What `docker run` is given for the machine: what it mounts, where the
    command runs, the stand-ins as its variables, and who runs it."""
    account = (["-u", "0", "-e", "HOME=/root"] if machine.root else
               ["-u", "1000:1000", "-e", "HOME=/home/ros"])
    return ["--hostname", "robot", *hosts(machine), *volumes(machine, place), *settings(machine),
            "-e", "RBM_SYSTEMCTL=/usr/local/bin/systemctl", "-e", "RBM_JOURNALCTL=/usr/local/bin/journalctl",
            *account, image(machine.image)]


def capture(shot, place):
    """What the terminal showed from the command on: rbm in the container.

    The terminal of the container carries stderr into stdout, in order.
    """
    return subprocess.run(
        ["docker", "run", "-t", "--rm", *docker(shot, place), "rbm", *shot.arguments.split()],
        stdout=subprocess.PIPE, check=False,
    ).stdout.decode("utf-8", "replace")


def show(shot, place):
    """What a viewer wrote to the terminal it took, until it was left.

    The terminal is one of SCREEN with a stand-in for the journal that
    prints its lines at once, so the screen is whole once nothing has come
    for a while: `q` is written then, and what came up to the viewer leaving
    the screen is returned.
    """
    rows, columns = SCREEN
    name = "rbm-screenshot-" + shot.name
    subprocess.run(["docker", "rm", "-f", name], capture_output=True, check=False)
    pid, terminal = pty.fork()
    if pid == 0:  # the viewer's terminal, where docker then rbm runs
        try:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))
            os.execvp("docker", ["docker", "run", "-it", "--name", name,
                                 *docker(shot, place), "rbm", *shot.arguments.split()])
        except OSError as error:
            os.write(2, f"docker: {error}\n".encode())
            os._exit(125)
    shown = b""
    came = time.monotonic()
    deadline, left = came + 120, False
    while True:
        if time.monotonic() > deadline:
            os.kill(pid, signal.SIGKILL)
            subprocess.run(["docker", "rm", "-f", name], capture_output=True, check=False)
            os.waitpid(pid, 0)
            sys.exit(f"the viewer of {shot.name} did not end; the terminal showed:\n"
                     + shown.decode("utf-8", "replace"))
        if select.select([terminal], [], [], 0.1)[0]:
            try:
                chunk = os.read(terminal, 1 << 16)
            except OSError:  # the viewer ended, and the terminal with it
                break
            if not chunk:
                break
            shown += chunk
            came = time.monotonic()
        elif not left and b"q quit" in shown and time.monotonic() - came > 1.5:
            os.write(terminal, b"q")
            left = True
            deadline = min(deadline, time.monotonic() + 10)
    os.close(terminal)
    ended = os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1])
    if ended:
        sys.exit(f"the viewer of {shot.name} did not end well; the terminal showed:\n"
                 + shown.decode("utf-8", "replace"))
    # After the alternate screen is left, what comes is the terminal's own.
    return shown.split(b"\x1b[?1049l")[0].decode("utf-8", "replace")


def session(demo, place):
    """What the terminal of a demo showed, from its shell on.

    The container is the machine, with systemd as its first process, by name,
    so that a command that needs root asks for the password as it would
    there; the shell of the demo is started in it on a terminal of
    DEMO_SCREEN, as ros with the groups a login gives, or as root. The steps
    of the demo are taken as a user would: a line is typed and Enter pressed,
    then the prompt is waited for; a key is pressed and what comes is read
    until nothing has for a while. At the end the container is stopped,
    whatever is on the terminal: a panel or a menu stays as it stood.
    """
    rows, columns = DEMO_SCREEN
    name = "rbm-screenshot-" + demo.slug
    subprocess.run(["docker", "rm", "-f", name], capture_output=True, check=False)
    start = "".join(" ".join(command) + " >/dev/null 2>&1 & " for command in demo.beside)
    subprocess.run(["docker", "run", "-d", "--name", name, "--hostname", "robot", *hosts(demo),
                    *volumes(demo, place), "-u", "0", "-e", "HOME=/root", image(demo.image), "sh", "-c",
                    start + "cp /bin/sleep /usr/local/bin/systemd && exec /usr/local/bin/systemd infinity"],
                   check=True, stdout=subprocess.DEVNULL)
    if demo.index:
        # The machine trusts the index as it trusts GitHub.
        subprocess.run(["docker", "exec", "-u", "0", name, "sh", "-c",
                        "cat /fake/index/cert.pem >> /etc/ssl/certs/ca-certificates.crt"], check=True)
    if demo.root:
        account, shell = ["-u", "0", "-e", "HOME=/root"], [demo.shell]
    else:
        account, shell = ["-u", "0", "-e", "HOME=/home/ros"], ["setpriv", "--reuid=1000", "--regid=1000",
                                                               "--init-groups", demo.shell]
    pid, terminal = pty.fork()
    if pid == 0:  # the terminal of the shell, where docker runs it
        try:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))
            os.execvp("docker", ["docker", "exec", "-it", *account, *settings(demo), name, *shell])
        except OSError as error:
            os.write(2, f"docker: {error}\n".encode())
            os._exit(125)
    shown = b""
    came = time.monotonic()
    deadline = came + 180
    # The prompt as bash writes it: a STX may come before its last sign,
    # where readline ends what it counts as invisible in the prompt.
    user = "root" if demo.root else "ros"
    prompt = re.compile(re.escape(
        f"\x1b[01;32m{user}@robot\x1b[00m:\x1b[01;34m{demo.where}\x1b[00m".encode()
    ) + rb"\x02?" + re.escape(b"# " if demo.root else b"$ "))

    def read(wait):
        """What came in `wait` seconds, if anything."""
        nonlocal shown, came
        if select.select([terminal], [], [], wait)[0]:
            try:
                chunk = os.read(terminal, 1 << 16)
            except OSError:  # the shell ended, and the terminal with it
                return b""
            shown += chunk
            came = time.monotonic()
            return chunk
        return b""

    def settle(quiet=SETTLE):
        """Reads until nothing has come for `quiet` seconds."""
        while time.monotonic() - came < quiet:
            if time.monotonic() > deadline:
                break
            read(quiet - (time.monotonic() - came))

    def until(text):
        """Reads until `text` is on the terminal."""
        want = text.encode()
        while want not in shown and time.monotonic() < deadline:
            read(0.1)
        if want not in shown:
            sys.exit(f"the terminal of {demo.slug} never showed {text!r}; it showed:\n"
                     + shown.decode("utf-8", "replace").replace("\x1b", "ESC"))

    def prompts():
        """How often the prompt came."""
        return len(prompt.findall(shown))

    def came_back():
        """Says so where the shell did not come back to its prompt."""
        sys.exit(f"the shell of {demo.slug} did not come back to its prompt; the terminal showed:\n"
                 + shown.decode("utf-8", "replace").replace("\x1b", "ESC"))

    def presses(count):
        """Reads until the prompt came `count` times more."""
        target = prompts() + count
        while prompts() < target and time.monotonic() < deadline:
            read(0.1)
        if prompts() < target:
            came_back()

    presses(1)  # the shell's first prompt

    def command(line):
        """Types `line`, presses Enter and waits for the prompt to come back;
        where sudo asks for the password of ros on the way, types it."""
        time.sleep(0.3)
        os.write(terminal, line.encode())
        time.sleep(0.3)
        os.write(terminal, b"\r")
        target, answered = prompts(), shown.count(ASKING)
        while prompts() <= target and time.monotonic() < deadline:
            if shown.count(ASKING) > answered:
                time.sleep(0.6)
                os.write(terminal, b"ros\r")
                answered = shown.count(ASKING)
            read(0.1)
        if prompts() <= target:
            came_back()

    for step in demo.steps:
        if isinstance(step, str):
            command(step)
            continue
        kind, *rest = step
        value = rest[0] if rest else None
        if kind == "type":
            time.sleep(0.3)
            os.write(terminal, value.encode())
            time.sleep(0.3)
        elif kind == "key":
            # What the key brings may take a moment: the quiet is counted
            # from the key, not from what came before it.
            os.write(terminal, KEYS[value])
            came = time.monotonic()
            settle()
        elif kind == "until":
            until(value)
        elif kind == "prompt":
            presses(1)
        elif kind == "sleep":
            settle(value)
        else:
            sys.exit(f"screenshots.py: unknown step {step!r}")
    os.close(terminal)
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    os.waitpid(pid, 0)
    subprocess.run(["docker", "rm", "-f", name], capture_output=True, check=False)
    return shown.decode("utf-8", "replace")


def parse(text):
    """The rows of the screen, each a list of (character, attributes)."""
    attrs = dict(PLAIN)
    rows = []
    for line in text.replace("\r\n", "\n").split("\n"):
        row = []
        texts, sequences = CSI.split(line), CSI.findall(line)
        for index, part in enumerate(texts):
            row.extend((char, attrs) for char in part)
            if index < len(sequences) and sequences[index].endswith("m"):
                attrs = styled(sequences[index][2:-1], dict(attrs))
        rows.append(row)
    while len(rows) > 1 and not rows[-1]:
        rows.pop()
    return rows


class Screen:
    """A terminal of so many rows and columns, and what came to it.

    What a shell, zsh above all, and a viewer of rbm write is understood: where
    the cursor goes, what is cleared and scrolled, the screen it works on, and
    the colors `styled` reads. Anything else is an error, as the image would be
    wrong.
    """

    def __init__(self, rows, columns):
        self.rows, self.columns = rows, columns
        self.scrolled = []  # the rows that went out at the top
        self.grid = [self.blank() for _ in range(rows)]
        self.row = self.column = 0
        # A character printed in the last column: the next one starts a row.
        self.pending = False
        self.attrs = dict(PLAIN)
        self.saved = (0, 0, dict(PLAIN))
        self.region = (0, rows)  # the rows a scroll moves, from, up to

    def blank(self):
        return [(" ", dict(PLAIN)) for _ in range(self.columns)]

    def put(self, row, column, char):
        self.grid[row][column] = (char, dict(self.attrs))

    def move(self, row, column):
        self.row = min(max(row, 0), self.rows - 1)
        self.column = min(max(column, 0), self.columns - 1)
        self.pending = False

    def scroll(self, by):
        """Moves the rows of the region by `by`, up where it is positive:
        blank rows come in behind them, and the top goes to the history
        where the region is the whole screen."""
        top, bottom = self.region
        rows = self.grid[top:bottom]
        if by > 0:
            if top == 0 and bottom == self.rows:
                self.scrolled.extend(rows[:by])
            del rows[:by]
            rows.extend(self.blank() for _ in range(by))
        elif by < 0:
            del rows[by:]
            rows[0:0] = [self.blank() for _ in range(-by)]
        self.grid[top:bottom] = rows

    def line_feed(self):
        """One row down, the column as it was: the terminal of a pty carries
        a return with every line feed."""
        if self.row == self.region[1] - 1:
            self.scroll(1)
        elif self.row < self.rows - 1:
            self.row += 1
        self.pending = False

    def erase(self, row, first, last):
        """Blank cells in row `row`, from column `first` up to `last`."""
        self.grid[row][first:last] = [(" ", dict(PLAIN)) for _ in range(last - first)]

    def print(self, char):
        if self.pending:  # the last column is full: the next row, from the first
            self.line_feed()
            self.column = 0
        self.put(self.row, self.column, char)
        if self.column == self.columns - 1:
            self.pending = True
        else:
            self.column += 1

    def feed(self, text):
        """What came to the terminal."""
        index, length = 0, len(text)
        while index < length:
            char = text[index]
            if char == "\x1b":
                index = self.escape(text, index)
                continue
            if char in "\n\x0b\x0c":
                self.line_feed()
            elif char == "\r":
                self.column = self.pending = 0
            elif char == "\b":
                self.column = max(self.column - 1, 0)
                self.pending = False
            elif char == "\t":
                self.column = min(self.columns - 1, (self.column // 8 + 1) * 8)
                self.pending = False
            elif char >= " ":
                self.print(char)
            # BEL, SO, SI and the other controls change nothing.
            index += 1

    def escape(self, text, index):
        """One escape sequence from `index`: where it ends.

        A sequence cut off at the end of the text is left for what comes
        next, which never does here.
        """
        if index + 1 >= len(text):
            return index + 1
        kind, length = text[index + 1], len(text)
        if kind == "[":
            end = index + 2
            while end < length and "\x20" <= text[end] <= "\x3f":
                end += 1
            if end < length:
                self.csi(text[index + 2:end], text[end])
            return end + 1
        if kind in "]PX^_":  # OSC, DCS, SOS, PM and APC: a string, to BEL or ESC \
            end = index + 2
            while end < length and not (text[end] == "\x07" or text[end:end + 2] == "\x1b\\"):
                end += 1
            return end + (2 if text[end:end + 2] == "\x1b\\" else 1)
        if kind in "()*+#%.-/ ":  # a character set, or its relative
            return index + 3
        if kind == "7":
            self.saved = (self.row, self.column, dict(self.attrs))
        elif kind == "8":
            self.row, self.column, self.attrs = self.saved[0], self.saved[1], dict(self.saved[2])
            self.pending = False
        elif kind == "D":
            self.line_feed()
        elif kind == "E":
            self.column = 0
            self.line_feed()
        elif kind == "M":
            if self.row == self.region[0]:
                self.scroll(-1)
            else:
                self.move(self.row - 1, self.column)
        elif kind == "H":
            self.column = 0
        elif kind not in "=\\c":
            sys.exit(f"screenshots.py: the terminal was written {text[index:index + 12]!r}")
        return index + 2

    def csi(self, parameters, final):
        """One CSI sequence: `parameters` without the bracket, and its last
        character."""
        if final in "hln":  # the modes, and a report nothing answers
            return
        numbers = [int(number or 0) for number in parameters.lstrip("?<>=").split(";")] if parameters else []
        one = max(numbers[0] if numbers else 0, 1)
        two = max(numbers[1] if len(numbers) > 1 else 0, 1)
        if final == "A":
            self.move(self.row - one, self.column)
        elif final == "B":
            self.move(self.row + one, self.column)
        elif final == "C":
            self.move(self.row, self.column + one)
        elif final == "D":
            self.move(self.row, self.column - one)
        elif final == "E":
            self.move(self.row + one, 0)
        elif final == "F":
            self.move(self.row - one, 0)
        elif final in "G`":
            self.move(self.row, one - 1)
        elif final == "d":
            self.move(one - 1, self.column)
        elif final in "Hf":
            self.move(one - 1, two - 1)
        elif final == "J":
            if numbers[:1] in ([], [0]):
                self.erase(self.row, self.column, self.columns)
                for row in range(self.row + 1, self.rows):
                    self.grid[row] = self.blank()
            elif numbers[0] == 1:
                self.erase(self.row, 0, self.column + 1)
                for row in range(self.row):
                    self.grid[row] = self.blank()
            else:
                self.grid = [self.blank() for _ in range(self.rows)]
                if numbers[0] == 3:  # the history goes with the screen
                    self.scrolled = []
        elif final == "K":
            if numbers[:1] in ([], [0]):
                self.erase(self.row, self.column, self.columns)
            elif numbers[0] == 1:
                self.erase(self.row, 0, self.column + 1)
            else:
                self.erase(self.row, 0, self.columns)
        elif final == "X":
            self.erase(self.row, self.column, min(self.columns, self.column + one))
        elif final == "@":
            row = self.grid[self.row]
            count = min(one, self.columns - self.column)
            row[self.column + count:] = row[self.column:self.columns - count]
            self.erase(self.row, self.column, self.column + count)
        elif final == "P":
            row = self.grid[self.row]
            del row[self.column:self.column + one]
            row.extend([(" ", dict(PLAIN)) for _ in range(one)])
        elif final in "LM":
            top, bottom = self.region
            count = min(one, bottom - self.row)
            rows = self.grid[self.row:bottom]
            if final == "L":
                del rows[bottom - self.row - count:]
                rows[0:0] = [self.blank() for _ in range(count)]
            else:
                del rows[:count]
                rows.extend(self.blank() for _ in range(count))
            self.grid[self.row:bottom] = rows
        elif final in "ST":
            self.scroll(one if final == "S" else -one)
        elif final == "r":
            self.region = (one - 1, two if len(numbers) > 1 else self.rows)
            self.move(0, 0)
        elif final == "m":
            self.attrs = styled(parameters, self.attrs)
        elif final == "s":
            self.saved = (self.row, self.column, dict(self.attrs))
        elif final == "u":
            self.row, self.column, self.attrs = self.saved[0], self.saved[1], dict(self.saved[2])
        else:
            sys.exit(f"screenshots.py: the terminal was written \\x1b[{parameters}{final}")

    def lines(self):
        """Every row, those that scrolled out first, without blank cells at
        the end of a row."""
        return [cells[:len("".join(char for char, _ in cells).rstrip())]
                for cells in self.scrolled + self.grid]


def screen(text, rows, columns):
    """The rows of a terminal of so many rows and columns once `text` came to
    it: each a list of (character, attributes), blank cells at the end left
    out."""
    terminal = Screen(rows, columns)
    terminal.feed(text)
    return terminal.lines()


def styled(parameters, attrs):
    """What one SGR sequence changes in the attributes: colors of the 16, of
    the 256 and of the screen, bold, dim and reverse, which is all a shell
    and rbm write."""
    codes = [int(code) if code else 0 for code in parameters.split(";")] if parameters else [0]
    index = 0
    while index < len(codes):
        code = codes[index]
        if code == 0:
            attrs = dict(PLAIN)
        elif code == 1:
            attrs["bold"] = True
        elif code == 2:
            attrs["dim"] = True
        elif code == 7:
            attrs["reverse"] = True
        elif code in (21, 22):
            attrs["bold"] = attrs["dim"] = False
        elif code == 27:
            attrs["reverse"] = False
        elif code in (38, 48):
            # 38;5;n of the 256, or 38;2;r;g;b of the screen
            where = "fg" if code == 38 else "bg"
            if codes[index + 1] == 5:
                attrs[where] = palette(codes[index + 2])
                index += 2
            else:
                attrs[where] = tuple(codes[index + 2:index + 5])
                index += 4
        elif code == 39:
            attrs["fg"] = None
        elif code == 49:
            attrs["bg"] = None
        elif 30 <= code <= 37 or 90 <= code <= 97:
            attrs["fg"] = ("bright_" if code >= 90 else "") + BASIC[code % 10]
        elif 40 <= code <= 47 or 100 <= code <= 107:
            attrs["bg"] = ("bright_" if code >= 100 else "") + BASIC[code % 10]
        index += 1
    return attrs


def palette(number):
    """A color of the 256 as a triple, as xterm has them: the 16 of the
    terminal, a cube of 6 by 6 by 6, and 24 grays."""
    if number < 16:
        name = ("bright_" if number >= 8 else "") + BASIC[number % 8]
        return rgb(THEME[name])
    if number < 232:
        levels = (0, 95, 135, 175, 215, 255)
        number -= 16
        return tuple(levels[(number >> shift) & 5] for shift in (4, 2, 0))
    return (8 + 10 * (number - 232),) * 3


def color(value):
    """A color of the palette as a triple, or of the screen as it was
    given."""
    return value if isinstance(value, tuple) else rgb(THEME[value])


def rgb(color):
    """A color of the palette as a triple."""
    return tuple(int(color[index:index + 2], 16) for index in (1, 3, 5))


def mix(first, second, weight):
    """`first`, moved toward `second` by `weight`."""
    return tuple(round(a * (1 - weight) + b * weight)
                 for a, b in zip(first, second))


def scale(value):
    return round(value * SCALE)


def font(bold, size):
    """A face of the font at a size in pixels: where RBM_FONT_DIR says, or
    the system's.

    fc-match answers with another font when the family is not installed,
    which is checked: a proportional one would spoil the grid. The system's
    is one file for every weight, so the face is picked inside it.
    """
    face = "Bold" if bold else "Regular"
    stem = FAMILY.replace(" ", "")
    if FONT_DIR:
        path = Path(FONT_DIR) / f"{stem}-{face}.ttf"
    else:
        path = subprocess.run(["fc-match", "-f", "%{file}",
                               FAMILY + ":style=" + face],
                              capture_output=True, text=True,
                              check=True).stdout
    loaded = ImageFont.truetype(str(path), scale(size))
    if stem not in loaded.getname()[0].replace(" ", ""):
        sys.exit(f"{FAMILY} is not installed: on Ubuntu, "
                 "sudo apt install fonts-ubuntu; or set RBM_FONT_DIR to a "
                 f"directory with {stem}-Regular.ttf and -Bold.ttf")
    try:
        faces = [named.decode() for named in loaded.get_variation_names()]
    except OSError:  # one file per face: this is the face
        faces = []
    if faces:
        loaded.set_variation_by_name(face)
    return loaded


def fallback(character, bold, size):
    """A face of a monospace font that has `character`, for where the font of
    the terminal has none: a terminal asks fontconfig for one, as here.
    """
    style = "Bold" if bold else "Regular"
    path = subprocess.run(
        ["fc-match", "-f", "%{file}",
         f"monospace:style={style}:charset={ord(character):x}"],
        capture_output=True, text=True, check=True).stdout
    return ImageFont.truetype(path, scale(size))


def draw(rows, title, look=None):
    """A terminal window around the rows: a title bar, the text, a shadow
    where the look has a margin."""
    look = LOOK if look is None else look
    size, line = look["size"], look["line"]
    regular, bold = font(False, size), font(True, size)
    ascent, descent = regular.getmetrics()
    # A character the font has no glyph of comes out as the one it draws for
    # an unassigned code point; those are drawn by another font.
    absent = {weight: bytes(face.getmask("\u0378"))
              for weight, face in ((False, regular), (True, bold))}
    others = {}
    leading = scale(line) - ascent - descent
    advance = regular.getlength("M")

    left, top, right, bottom = [scale(value) for value in look["padding"]]
    if look["width"] is None:
        columns = max(64, max((len(row) for row in rows), default=0))
        width = left + right + round(columns * advance)
    else:
        width = scale(look["width"])
    body = scale(look["title"]) + top + bottom + len(rows) * scale(line)
    margin = [scale(value) for value in look["margin"]]
    image = Image.new("RGBA", (width + margin[0] + margin[2], body + margin[1] + margin[3]))

    if any(margin):
        # The shadow: the shape of the window, blurred and moved down a little.
        shape = Image.new("L", image.size, 0)
        box = [margin[0], margin[1], margin[0] + width, margin[1] + body]
        ImageDraw.Draw(shape).rounded_rectangle(box, scale(look["radius"]), fill=110)
        shadow = Image.new("L", image.size, 0)
        blurred = shape.filter(ImageFilter.GaussianBlur(scale(10)))
        shadow.paste(blurred, (0, scale(8)))
        image.paste(BLACK + (255,), (0, 0), shadow)

    window = Image.new("RGBA", (width, body))
    painter = ImageDraw.Draw(window)
    background, foreground = rgb(THEME["background"]), rgb(THEME["foreground"])
    edge, radius, title_height = [width - 1, body - 1], scale(look["radius"]), scale(look["title"])
    painter.rounded_rectangle([0, 0] + edge, radius, fill=background + (255,))
    painter.rounded_rectangle([0, 0, width - 1, title_height + radius], radius,
                              fill=mix(background, WHITE, 0.07) + (255,))
    painter.rectangle([0, title_height, width - 1, title_height + radius], fill=background + (255,))
    painter.rounded_rectangle([0, 0] + edge, radius,
                              outline=mix(background, WHITE, 0.14) + (255,), width=SCALE)
    for index in range(3):
        cx, cy = scale(look["dot"] * (index + 1)), scale(look["title"] / 2)
        r = scale(look["dot_radius"])
        painter.ellipse([cx - r, cy - r, cx + r, cy + r], fill=rgb(DOTS[index]) + (255,))
    painter.text((width / 2, scale(look["title"] / 2)), title, font=font(False, look["title_size"]),
                 fill=mix(foreground, background, 0.35) + (255,), anchor="mm")

    for number, row in enumerate(rows):
        baseline = title_height + top + ascent + leading // 2 + number * scale(line)
        # What lies behind the text: the background of a cell, and the
        # foreground of one in reverse video.
        start = None
        for column, (char, attrs) in enumerate([*row, (" ", PLAIN)]):
            back = None
            if attrs["reverse"]:
                back = color(attrs["fg"]) if attrs["fg"] else foreground
            elif attrs["bg"]:
                back = color(attrs["bg"])
            if back != start:
                if start is not None:
                    painter.rectangle([left + (start_column) * advance, baseline - ascent - leading // 2,
                                       left + column * advance, baseline + descent + leading - leading // 2],
                                      fill=start + (255,))
                start, start_column = back, column
        for column, (char, attrs) in enumerate(row):
            if attrs["reverse"]:
                color_ = background if attrs["bg"] is None else color(attrs["bg"])
            else:
                color_ = foreground if attrs["fg"] is None else color(attrs["fg"])
            if attrs["dim"]:
                color_ = mix(color_, background, 0.5)
            weight = attrs["bold"]
            face = bold if weight else regular
            if char != " " and bytes(face.getmask(char)) == absent[weight]:
                face = others.setdefault((char, weight), fallback(char, weight, size))
            painter.text((left + column * advance, baseline), char, font=face, fill=color_ + (255,), anchor="ls")
    image.alpha_composite(window, (margin[0], margin[1]))
    return image


def demo_rows(demo, text):
    """The rows of the terminal of a demo, from its first line to its last:
    a prompt that ends the terminal, waiting for a command, is left out."""
    rows = screen(text, *DEMO_SCREEN)
    while rows and not rows[0]:
        rows.pop(0)
    while rows and not rows[-1]:
        rows.pop()
    user = "root" if demo.root else "ros"
    waiting = f"{user}@robot:{demo.where}{'#' if demo.root else '$'} "
    if rows and "".join(char for char, _ in rows[-1]) == waiting.rstrip():
        rows.pop()
    return rows


def main():
    names = sys.argv[1:] or [shot.name for shot in SHOTS] + [demo.slug for demo in DEMOS]
    OUTPUT.mkdir(parents=True, exist_ok=True)
    DIAGRAMS.mkdir(parents=True, exist_ok=True)
    for shot in SHOTS:
        if shot.name in names:
            place = stage(shot)
            if shot.screen:
                rows = parse(shot.prompt) + screen(show(shot, place), *SCREEN)
            else:
                rows = parse(shot.prompt + capture(shot, place))
            picture = draw(rows, shot.title)
            picture.save(OUTPUT / (shot.name + ".png"), optimize=True)
            size = f"{picture.width // SCALE}x{picture.height // SCALE}"
            print(f"{OUTPUT.relative_to(ROOT)}/{shot.name}.png {size}")
    for demo in DEMOS:
        if demo.slug in names:
            picture = draw(demo_rows(demo, session(demo, stage(demo))), demo.title, DEMO_LOOK)
            picture.save(DIAGRAMS / (demo.slug + "-terminal.png"), optimize=True)
            size = f"{picture.width // SCALE}x{picture.height // SCALE}"
            print(f"{DIAGRAMS.relative_to(ROOT)}/{demo.slug}-terminal.png {size}")
    unknown = set(names) - {shot.name for shot in SHOTS} - {demo.slug for demo in DEMOS}
    if unknown:
        sys.exit("unknown image: " + ", ".join(sorted(unknown)))


if __name__ == "__main__":
    main()
