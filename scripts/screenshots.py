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
from dataclasses import dataclass
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "docs/screenshots"
# Docker, as a snap here, sees nothing under /tmp.
SCRATCH = ROOT / "target/screenshots"
BINARY = Path(os.environ.get("RBM_BINARY") or ROOT / "target/debug/rbm")
FONT_DIR = os.environ.get("RBM_FONT_DIR")
UBUNTU, JAZZY = "ubuntu:24.04", "ros:jazzy-ros-base"

# The accounts of the machine of the README.
PASSWD = "".join(("root:x:0:0:root:/root:/bin/bash\n",
                  "ros:x:1000:1000:ROS,,,:/home/ros:/bin/bash\n"))
GROUP = "".join(("root:x:0:\n", "ros:x:1000:\n"))

# The example configuration of the README, without its submodules, as the
# machine of the images has no workspace below this one, and with its two long
# descriptions cut short, so that the images stay legible.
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

SETUP = """\
# generated by colcon
COLCON_CURRENT_PREFIX="$(builtin cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$COLCON_CURRENT_PREFIX/local_setup.bash"
"""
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

# Answers `show` for the units of robot_ws as systemd would have them some time
# after `rbm apply`: soem-bringup failed, listener not installed yet, and so
# `not-found`; anything else is `not-found` too. Each entry is one line: the
# unit, its description, its states, how long it has been up in seconds, how
# often systemd started it again, and how its last run ended. Does nothing for
# the rest.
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

# The entries of the journal that `rbm logs` reads, as `journalctl` prints
# them with --output=json: the last lines of the services of the example,
# then nothing more until the viewer is left.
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
first=1
for entry in "${entries[@]}"; do
  IFS='|' read -r unit priority offset message <<<"$entry"
  ((first)) || echo
  first=0
  printf '{"__REALTIME_TIMESTAMP":"%s","PRIORITY":"%s","_SYSTEMD_UNIT":"%s","MESSAGE":"%s"}\n' \
    "$((base + offset))" "$priority" "$unit" "$message"
done
# Following: what comes next is waited for.
sleep 1000
"""


@dataclass
class Shot:
    """A command of rbm, run in one directory of the home directory."""

    name: str
    image: str
    directory: str
    arguments: str
    # Whether root runs it, as after the password a command that deploys asks
    # for: the unit files go into /etc.
    root: bool = False
    # The files of the directory: those of robot_ws, those of the example
    # configuration without its demo nodes, those of a workspace with
    # submodules, or none.
    workspace: str = "robot"
    # A viewer that takes the whole terminal, shown as it stands once the
    # services wrote their lines, over the prompt that started it.
    screen: bool = False

    @property
    def path(self):
        """Where the prompt shows the directory: ~ for the home itself."""
        return "~" + ("/" + self.directory if self.directory else "")

    @property
    def prompt(self):
        """The line the command was typed on, colored as bash shows it."""
        command = "rbm " + self.arguments
        user, path, reset = "\x1b[01;32m", "\x1b[01;34m", "\x1b[00m"
        return f"{user}ros@robot{reset}:{path}{self.path}{reset}$ {command}\n"

    @property
    def title(self):
        return "ros@robot: " + self.path


SHOTS = [
    Shot("status", UBUNTU, "robot_ws", "status"),
    Shot("apply", JAZZY, "robot_ws", "apply", root=True, workspace="example"),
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
# The font of GNOME Terminal on Ubuntu, at the size it starts with: 13
# points, which are 17 pixels on a screen of 96 dots an inch.
FAMILY = "Ubuntu Sans Mono"
SCALE = 2
SIZE, LINE_HEIGHT = 17, 21
PADDING = (20, 16, 20, 18)  # left, top, right, bottom
MARGIN = (12, 12, 12, 30)
TITLE_HEIGHT, RADIUS, TITLE_SIZE = 36, 10, 13
DOTS = ("#ff5f57", "#febc2e", "#28c840")
PLAIN = {"fg": None, "bold": False, "dim": False}
CSI = re.compile("\x1b\\[[0-9;?]*[A-Za-z]")
# The terminal a viewer is drawn on, in rows and columns: the status line of
# `rbm logs` names every service of the example, which takes 120 columns.
SCREEN = (17, 124)


def stage(shot):
    """What the container mounts: a home directory, the accounts, the stand-in.

    Returns the directory all of it is in.
    """
    place = SCRATCH / shot.name
    shutil.rmtree(place, ignore_errors=True)
    (place / "etc").mkdir(parents=True)
    (place / "etc/passwd").write_text(PASSWD)
    (place / "etc/group").write_text(GROUP)
    for name, stand_in in (("systemctl", SYSTEMCTL), ("journalctl", JOURNALCTL)):
        (place / name).write_text(stand_in)
        (place / name).chmod(0o755)
    workspace = place / "home/ros" / shot.directory
    workspace.mkdir(parents=True)
    files = {"robot": {"rbm.toml": ROBOT_WS, "install/setup.bash": SETUP},
             "example": {"rbm.toml": ROBOT_WS_EXAMPLE,
                         "install/setup.bash": SETUP},
             "modules": MODULES}.get(shot.workspace, {})
    for path, text in files.items():
        (workspace / path).parent.mkdir(parents=True, exist_ok=True)
        (workspace / path).write_text(text)
    return place


def command(shot, place):
    """What `docker run` is given to start rbm in the container."""
    account = (["-u", "0", "-e", "HOME=/root"] if shot.root else
               ["-u", "1000:1000", "-e", "HOME=/home/ros"])
    return ["--rm", "--hostname", "robot",
            "-v", f"{place}/home/ros:/home/ros",
            "-v", f"{place}/etc/passwd:/etc/passwd:ro",
            "-v", f"{place}/etc/group:/etc/group:ro",
            "-v", f"{place}/systemctl:/fake/systemctl:ro",
            "-v", f"{place}/journalctl:/fake/journalctl:ro",
            "-v", f"{BINARY}:/usr/local/bin/rbm:ro",
            "-w", "/home/ros" + ("/" + shot.directory if shot.directory else ""),
            "-e", "TERM=xterm-256color", "-e", "RBM_SYSTEMCTL=/fake/systemctl",
            "-e", "RBM_JOURNALCTL=/fake/journalctl",
            *account, shot.image, "rbm", *shot.arguments.split()]


def capture(shot, place):
    """What the terminal showed from the command on: rbm in the container.

    The terminal of the container carries stderr into stdout, in order.
    """
    return subprocess.run(
        ["docker", "run", "-t", *command(shot, place)],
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
                                 *command(shot, place)])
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


def screen(text, rows, columns):
    """The rows of a terminal of so many rows and columns once `text` came to
    it: each a list of (character, attributes), blank cells at the end left
    out.

    What a viewer of rbm writes is understood: where the cursor goes, what
    is cleared, the screen it works on, and the colors `styled` reads.
    Anything else is an error, as the image would be wrong.
    """
    blank = lambda: [(" ", dict(PLAIN)) for _ in range(columns)]
    grid = [blank() for _ in range(rows)]
    attrs, (row, column) = dict(PLAIN), (0, 0)

    def move(first, second):
        nonlocal row, column
        row = min(max(first, 1), rows) - 1
        column = min(max(second, 1), columns) - 1

    texts, sequences = CSI.split(text), CSI.findall(text)
    for index, part in enumerate(texts):
        for char in part:
            if char == "\x1b":
                sys.exit(f"screenshots.py: the viewer wrote {part!r}")
            if char == "\n":
                move(row + 2, column + 1)
            elif char == "\r":
                column = 0
            elif char == "\b":
                column = max(column - 1, 0)
            elif char >= " ":
                grid[row][column] = (char, dict(attrs))
                move(row + 1, column + 2)
        if index < len(sequences):
            parameters, final = sequences[index][2:-1], sequences[index][-1]
            numbers = [int(number or 0) for number in parameters.lstrip("?").split(";")]
            if final in "Hf":
                move(numbers[0], numbers[1] if len(numbers) > 1 else 1)
            elif final == "J" and numbers[0] == 2:
                grid = [blank() for _ in range(rows)]
            elif final == "K":
                grid[row][column:] = [(" ", dict(PLAIN)) for _ in grid[row][column:]]
            elif final == "m":
                attrs = styled(parameters, attrs)
            elif not (final in "hl" and parameters.startswith("?")):
                sys.exit(f"screenshots.py: the viewer wrote {sequences[index]!r}")
    return [cells[:len("".join(char for char, _ in cells).rstrip())] for cells in grid]


def styled(parameters, attrs):
    """What one SGR sequence changes in the attributes: colors of the 16,
    bold and dim, which is all rbm writes."""
    codes = [int(code) if code else 0 for code in parameters.split(";")]
    for code in codes or [0]:
        if code == 0:
            attrs = dict(PLAIN)
        elif code == 1:
            attrs["bold"] = True
        elif code == 2:
            attrs["dim"] = True
        elif code in (21, 22):
            attrs["bold"] = attrs["dim"] = False
        elif 30 <= code <= 37 or 90 <= code <= 97:
            attrs["fg"] = ("bright_" if code >= 90 else "") + BASIC[code % 10]
    return attrs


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


def fallback(character, bold):
    """A face of a monospace font that has `character`, for where the font of
    the terminal has none: a terminal asks fontconfig for one, as here.
    """
    style = "Bold" if bold else "Regular"
    path = subprocess.run(
        ["fc-match", "-f", "%{file}",
         f"monospace:style={style}:charset={ord(character):x}"],
        capture_output=True, text=True, check=True).stdout
    return ImageFont.truetype(path, scale(SIZE))


def draw(rows, title):
    """A terminal window around the rows: a title bar, the text, a shadow."""
    regular, bold = font(False, SIZE), font(True, SIZE)
    ascent, descent = regular.getmetrics()
    # A character the font has no glyph of comes out as the one it draws for
    # an unassigned code point; those are drawn by another font.
    absent = {weight: bytes(face.getmask("\u0378"))
              for weight, face in ((False, regular), (True, bold))}
    others = {}
    leading = scale(LINE_HEIGHT) - ascent - descent

    columns = max(64, max((len(row) for row in rows), default=0))
    left, top, _, bottom = [scale(value) for value in PADDING]
    width = left + scale(PADDING[2]) + round(columns * regular.getlength("M"))
    body = scale(TITLE_HEIGHT) + top + bottom + len(rows) * scale(LINE_HEIGHT)
    margin = [scale(value) for value in MARGIN]
    image = Image.new("RGBA", (width + margin[0] + margin[2],
                               body + margin[1] + margin[3]))

    # The shadow: the shape of the window, blurred and moved down a little.
    shape = Image.new("L", image.size, 0)
    box = [margin[0], margin[1], margin[0] + width, margin[1] + body]
    ImageDraw.Draw(shape).rounded_rectangle(box, scale(RADIUS), fill=110)
    shadow = Image.new("L", image.size, 0)
    blurred = shape.filter(ImageFilter.GaussianBlur(scale(10)))
    shadow.paste(blurred, (0, scale(8)))
    image.paste(BLACK + (255,), (0, 0), shadow)

    window = Image.new("RGBA", (width, body))
    painter = ImageDraw.Draw(window)
    background, foreground = rgb(THEME["background"]), rgb(THEME["foreground"])
    edge, radius = [width - 1, body - 1], scale(RADIUS)
    painter.rounded_rectangle([0, 0] + edge, radius, fill=background + (255,))
    painter.rounded_rectangle(
        [0, 0, width - 1, scale(TITLE_HEIGHT + RADIUS)], radius,
        fill=mix(background, WHITE, 0.07) + (255,))
    painter.rectangle([0, scale(TITLE_HEIGHT), width - 1,
                       scale(TITLE_HEIGHT + RADIUS)], fill=background + (255,))
    painter.rounded_rectangle([0, 0] + edge, radius,
                              outline=mix(background, WHITE, 0.14) + (255,),
                              width=SCALE)
    for index, color in enumerate(DOTS):
        cx, cy = scale(20 + 20 * index), scale(TITLE_HEIGHT / 2)
        painter.ellipse(
            [cx - scale(6), cy - scale(6), cx + scale(6), cy + scale(6)],
            fill=rgb(color) + (255,))
    painter.text((width / 2, scale(TITLE_HEIGHT / 2)), title,
                 font=font(False, TITLE_SIZE),
                 fill=mix(foreground, background, 0.35) + (255,), anchor="mm")

    advance = regular.getlength("M")
    for number, row in enumerate(rows):
        baseline = scale(TITLE_HEIGHT) + top + ascent + leading // 2
        baseline += number * scale(LINE_HEIGHT)
        for column, (char, attrs) in enumerate(row):
            color = rgb(THEME[attrs["fg"] or "foreground"])
            if attrs["dim"]:
                color = mix(color, background, 0.5)
            weight = attrs["bold"]
            face = bold if weight else regular
            if char != " " and bytes(face.getmask(char)) == absent[weight]:
                face = others.setdefault((char, weight), fallback(char, weight))
            painter.text(
                (left + column * advance, baseline), char,
                font=face, fill=color + (255,), anchor="ls")
    image.alpha_composite(window, (margin[0], margin[1]))
    return image


def main():
    names = sys.argv[1:] or [shot.name for shot in SHOTS]
    OUTPUT.mkdir(parents=True, exist_ok=True)
    for shot in SHOTS:
        if shot.name not in names:
            continue
        place = stage(shot)
        if shot.screen:
            rows = parse(shot.prompt) + screen(show(shot, place), *SCREEN)
        else:
            rows = parse(shot.prompt + capture(shot, place))
        image = draw(rows, shot.title)
        image.save(OUTPUT / (shot.name + ".png"), optimize=True)
        size = f"{image.width // SCALE}x{image.height // SCALE}"
        print(f"{OUTPUT.relative_to(ROOT)}/{shot.name}.png {size}")
    unknown = set(names) - {shot.name for shot in SHOTS}
    if unknown:
        sys.exit("unknown image: " + ", ".join(sorted(unknown)))


if __name__ == "__main__":
    main()
