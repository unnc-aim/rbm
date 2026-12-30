"""Dynamic completion on every Tab (Sequence)."""

import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from dd import Diagram, _rgba  # noqa: E402

W, H = 176, 56
ACTORS = (  # x, name, tag, sub, kind
    (48, "shell", "SHELL", "bash · zsh · fish", "input"),
    (280, "completion script", "SCRIPT", "a small registration", "backend"),
    (504, "rbm", "CLI", None, "focal"),
    (736, "rbm.toml", "FILE", "the nearest, and its family", "store"),
)
CENTERS = [x + W / 2 for x, *_ in ACTORS]
SHELL, SCRIPT, RBM, TOML = CENTERS
LIFELINE_BOTTOM = 436
# x, y, height: an activation bar of 8 on a lifeline, from the message it
# receives to the one it answers.
BARS = ((SCRIPT, 156, 252), (RBM, 208, 148), (TOML, 260, 44))
MESSAGES = (  # from x, to x, y, dashed, label
    (SHELL, SCRIPT - 4, 152, False, "TAB · THE WORD SO FAR"),
    (SCRIPT + 4, RBM - 4, 204, False, "RBM_COMPLETE=<shell> rbm"),
    (RBM + 4, TOML - 4, 256, False, "READ THE NEAREST FILE"),
    (TOML - 4, RBM + 4, 300, True, "SERVICES, DESCRIPTIONS"),
    (RBM - 4, SCRIPT + 4, 352, True, "CANDIDATES, RANKED"),
    (SCRIPT - 4, SHELL, 404, True, "OFFERED, WITH WHAT EACH IS"),
)
def draw():
    d = Diagram(960, LIFELINE_BOTTOM + 32)
    for dark in (False, True):
        c = Diagram.colors(dark)
        for cx in CENTERS:
            d._add("zones", dark, f'<line x1="{cx:g}" y1="{48 + H}" x2="{cx:g}" y2="{LIFELINE_BOTTOM}" stroke="{_rgba(c["ink_rgb"], 0.22)}" stroke-width="1" stroke-dasharray="3,3"/>')
        for cx, y, height in BARS:
            d._add("zones", dark, f'<rect x="{cx - 4:g}" y="{y}" width="8" height="{height}" fill="{_rgba(c["ink_rgb"], 0.06)}" stroke="{c["muted"]}" stroke-width="0.8"/>')
    for x1, x2, y, dashed, label in MESSAGES:
        d.path([(x1, y), (x2, y)], dash=dashed)
        d.label_h((x1 + x2) / 2, label, y)
    for x, name, tag, sub, kind in ACTORS:
        d.node(x, 48, W, H, name, tag=tag, sub=sub, kind=kind)
    return d


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "docs/diagrams"
    draw().write(
        out,
        "completion",
        "Dynamic completion on every Tab",
        "Sequence diagram of shell completion: the shell asks its small completion script on Tab, the script asks rbm,"
        " rbm reads the nearest rbm.toml and its family and answers ranked candidates, which the shell offers with what each is."
        " Below, a terminal: zsh after two Tabs on rbm restart, foxglove-bridge inserted and the candidates listed with what each is.",
        "Sequence · shell completion",
    )
