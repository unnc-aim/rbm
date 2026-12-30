"""The six questions of rbm add, as equal stages on one rail (Steps)."""

import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from dd import Diagram, _rgba  # noqa: E402

STAGES = [
    ("Choose packages", "as many as you tick", "by path or by name"),
    ("Choose how to run", "launch file or", "executable, one each"),
    ("Arguments", "every one, with", "its default offered"),
    ("Name, describe", "named after the package", "the description defaults"),
    ("Conflicts", "overwrite or skip,", "this one and the rest"),
    ("Preview and write", "listed with commands", "the file, named by path"),
]
FOCAL = 1
STAGE_W, START_X = 144, 48
RAIL_Y, RAIL_H = 48, 48
TITLE_Y, DESC_Y = 156, 180


def draw():
    d = Diagram(960, 232)
    centers = [START_X + index * STAGE_W + STAGE_W / 2 for index in range(len(STAGES))]
    cy = RAIL_Y + RAIL_H / 2
    # The rail, one segment a stage; the focal one in the tint between accent rules.
    for dark in (False, True):
        c = Diagram.colors(dark)
        for index in range(len(STAGES)):
            x = START_X + index * STAGE_W
            focal = index == FOCAL
            fill = c["accent_tint"] if focal else _rgba(c["ink_rgb"], 0.05 if index % 2 == 0 else 0.09)
            d._add("nodes", dark, f'<rect x="{x}" y="{RAIL_Y}" width="{STAGE_W}" height="{RAIL_H}" fill="{fill}"/>')
            if focal:
                d._add("nodes", dark, f'<line x1="{x}" y1="{RAIL_Y}" x2="{x + STAGE_W}" y2="{RAIL_Y}" stroke="{c["accent"]}" stroke-width="1"/>')
                d._add("nodes", dark, f'<line x1="{x}" y1="{RAIL_Y + RAIL_H}" x2="{x + STAGE_W}" y2="{RAIL_Y + RAIL_H}" stroke="{c["accent"]}" stroke-width="1"/>')
            d._add("nodes", dark, f'<circle cx="{centers[index]:g}" cy="{cy:g}" r="36" fill="{c["paper"]}"/>')
            d._add("nodes", dark, f'<circle cx="{centers[index]:g}" cy="{cy:g}" r="36" fill="{c["accent_tint"] if focal else c["paper"]}" stroke="{c["accent"] if focal else c["ink"]}" stroke-width="1"/>')
    for index, (title, first, second) in enumerate(STAGES):
        focal = index == FOCAL
        color = "accent" if focal else "ink"
        d.text(centers[index], cy + 4.5, f"{index + 1:02d}", size=12, color=color, anchor="middle", spacing="0.14em", weight="600")
        d.text(centers[index], TITLE_Y, title, size=12, color=color, family="sans", anchor="middle", weight="600")
        d.text(centers[index], DESC_Y, first, size=9, anchor="middle")
        d.text(centers[index], DESC_Y + 20, second, size=9, anchor="middle")
    return d


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "docs/diagrams"
    draw().write(
        out,
        "add",
        "The six questions of rbm add",
        "Steps diagram of the rbm add wizard: choose packages, choose how to run each one, give arguments, name and describe,"
        " resolve conflicts, then preview and write; every question offers all defaults for the package or for all that follow."
        " Below, a terminal: the wizard's first question, the packages to tick.",
        "Steps · rbm add",
    )
