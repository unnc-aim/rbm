"""The nearest rbm.toml and the workspaces below it (Tree)."""

import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from dd import Diagram  # noqa: E402

W, H = 240, 56
ROWS = (48, 164, 280)


def draw():
    d = Diagram(960, ROWS[-1] + H + 32)
    # The bus: the root drops to it, it carries the connectors to the children.
    buses = (
        "M 480 104 L 480 132 L 280 132 L 280 164",
        "M 480 132 L 680 132 L 680 164",
        "M 680 220 L 680 280",
    )
    for dark in (False, True):
        c = Diagram.colors(dark)
        for bus in buses:
            d._add("arrows", dark, f'<path d="{bus}" fill="none" stroke="{c["muted"]}" stroke-width="1"/>')
    for row, tier in zip(ROWS, ("TIER 0 · ROOT", "TIER 1", "TIER 2")):
        d.text(40, row + H / 2 + 3, tier, spacing="0.18em")
    d.node(360, ROWS[0], W, H, "robot_ws/rbm.toml", tag="ROOT", sub="perception · src/driver_ws", kind="focal")
    d.node(160, ROWS[1], W, H, "perception/rbm.toml", tag="WORKSPACE", sub="vision · detection")
    d.node(560, ROWS[1], W, H, "src/driver_ws/rbm.toml", tag="WORKSPACE", sub="driver-node")
    d.node(560, ROWS[2], W, H, "src/driver_ws/hw_ws/rbm.toml", tag="WORKSPACE", sub="registered in turn", kind="store")
    return d


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "docs/diagrams"
    draw().write(
        out,
        "scopes",
        "The nearest rbm.toml, and the workspaces below it",
        "Tree diagram of the example configuration: robot_ws/rbm.toml registers perception and src/driver_ws, which registers hw_ws in turn;"
        " a command works on the nearest file and what it registers, and a service of any of them can be named."
        " Below, a terminal in hw_ws: rbm list shows its own service first and the rest of the family after, and rbm restart driver-node asks for the password.",
        "Tree · scoping and submodules",
    )
