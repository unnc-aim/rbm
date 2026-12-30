"""Layer stack: how the modules of rbm stack, a command down to the machine."""

import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from dd import MONO, SANS, Diagram, _rgba, html  # noqa: E402

X, W, H = 120, 800, 64
TOP = 80

LAYERS = [
    ("L5", "cli::args · cli::completions", "the command line, its help, the completion engine", "plain"),
    ("L4", "ros::commands", "one file per command, and what they share", "shade"),
    ("L3", "ros::config · inspect · colcon · terminal", "rbm.toml, the ROS on the machine, the build tool", "plain"),
    ("L2", "ros::deploy", "unit files and plists, the marker lines, the registry", "focal"),
    ("L1", "systemd · launchd", "systemctl, journalctl, launchctl: the programs of the machine", "external"),
]


def stack(d):
    bottom = TOP + H * len(LAYERS)
    for dark in (False, True):
        c = d.colors(dark)
        ink, muted, soft, accent = c["ink"], c["muted"], c["soft"], c["accent"]
        ink_rgb, accent_rgb = c["ink_rgb"], c["accent_rgb"]
        paper2 = "#393e53" if dark else "#ececec"
        nodes = d.layers["nodes"][dark]
        rule = _rgba(ink_rgb, 0.12)
        # The direction column: a command above, calling down into the machine.
        nodes.append(f'<line x1="80" y1="{TOP}" x2="80" y2="{bottom - 8}" stroke="{_rgba(ink_rgb, 0.30)}" stroke-width="1"/>')
        nodes.append(f'<polygon points="76,{bottom - 8} 84,{bottom - 8} 80,{bottom}" fill="{muted}"/>')
        # The stack: top and bottom edges, and a hairline between the layers.
        for index in range(len(LAYERS) + 1):
            y = TOP + H * index
            nodes.append(f'<line x1="{X}" y1="{y}" x2="{X + W}" y2="{y}" stroke="{rule}" stroke-width="1"/>')
        for index, (tag, name, note, kind) in enumerate(LAYERS):
            y = TOP + H * index
            if kind == "focal":
                fill, stroke = c["accent_tint"], accent
            elif kind == "external":
                fill, stroke = _rgba(ink_rgb, 0.03), _rgba(ink_rgb, 0.30)
            elif kind == "shade":
                fill, stroke = paper2, None
            else:
                fill, stroke = c["paper"], None
            nodes.append(f'<rect x="{X}" y="{y}" width="{W}" height="{H}" fill="{fill}"/>')
            if stroke:
                nodes.append(f'<rect x="{X}" y="{y}" width="{W}" height="{H}" fill="none" stroke="{stroke}" stroke-width="1"/>')
        for index, (tag, name, note, kind) in enumerate(LAYERS):
            y = TOP + H * index
            focal = kind == "focal"
            nodes.append(f'<text x="{X + 20}" y="{y + 36}" fill="{accent if focal else muted}" font-size="8" font-family="{MONO}" letter-spacing="0.14em"{" font-weight=\"600\"" if focal else ""}>{tag}</text>')
            nodes.append(f'<text x="{X + 96}" y="{y + 38}" fill="{ink}" font-size="14" font-weight="600" font-family="{SANS}">{html.escape(name)}</text>')
            nodes.append(f'<text x="{X + W - 20}" y="{y + 38}" fill="{accent if focal else muted}" font-size="9" font-family="{MONO}" text-anchor="end" letter-spacing="0.08em">{html.escape(note)}</text>')
    d.text(60, TOP - 12, "A COMMAND", spacing="0.18em")
    d.text(60, bottom + 24, "CALLS DOWN", spacing="0.18em")


def draw():
    d = Diagram(960, TOP + H * len(LAYERS) + 56)
    stack(d)
    return d


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "docs/diagrams"
    draw().write(
        out,
        "layers",
        "How the modules stack",
        "Layer stack of rbm: the command line and its completion engine over the service commands, over rbm.toml, the ROS on the machine,"
        " the build tool and the terminal, over the deploy layer that writes the unit files and plists, over systemd and launchd;"
        " a command calls down the stack. Below, a terminal: rbm install --verbose, what the command says as it goes down the stack to systemctl.",
        "Layer stack · the modules of rbm",
    )
