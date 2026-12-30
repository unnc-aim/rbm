"""rbm status: the states of a service and what moves it between them."""

import html
import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from dd import MONO, SANS, Diagram, _rgba  # noqa: E402

W, H = 144, 80            # a state box
ROW1, ROW2 = 144, 328     # the top of each row
CY1, CY2 = 184, 368


def state(d, x, y, name, sub, *, kind="backend"):
    """A state: rounded by 8, a STATE tag, its name and what it means."""
    cx = x + W / 2
    if len(sub) * 5.58 > W - 12:
        d.problems.append(f"sub {sub!r} is too wide for a {W}px state")
    for dark in (False, True):
        c = d.colors(dark)
        focal = kind == "focal"
        fill, stroke = (c["accent_tint"], c["accent"]) if focal else (c["node"], c["ink"])
        tag_stroke = _rgba(c["accent_rgb"], 0.50) if focal else _rgba(c["ink_rgb"], 0.40)
        tag_fill = c["accent"] if focal else c["ink"]
        d._add("nodes", dark, f'<rect x="{x}" y="{y}" width="{W}" height="{H}" rx="8" fill="{c["paper"]}"/>')
        d._add("nodes", dark, f'<rect x="{x}" y="{y}" width="{W}" height="{H}" rx="8" fill="{fill}" stroke="{stroke}" stroke-width="1"/>')
        d._add("nodes", dark, f'<rect x="{x + 8}" y="{y + 8}" width="36" height="12" rx="2" fill="transparent" stroke="{tag_stroke}" stroke-width="0.8"/>')
        d._add("nodes", dark, f'<text x="{x + 26}" y="{y + 17}" fill="{tag_fill}" font-size="7" font-family="{MONO}" text-anchor="middle" letter-spacing="0.08em">STATE</text>')
        d._add("nodes", dark, f'<text x="{cx:g}" y="{y + 46}" fill="{c["ink"]}" font-size="12" font-weight="600" font-family="{SANS}" text-anchor="middle">{html.escape(name)}</text>')
        d._add("nodes", dark, f'<text x="{cx:g}" y="{y + 60}" fill="{c["muted"]}" font-size="9" font-family="{MONO}" text-anchor="middle">{html.escape(sub)}</text>')


def draw():
    d = Diagram(960, 496)
    mx, ix, ax = 88, 320, 552          # the row of MISSING, INACTIVE, ACTIVE
    rx, fx = 552, 784                  # RESTARTING under ACTIVE, FAILED beside it
    # the start, and the two ways out of MISSING
    d.path([(54, CY1), (mx, CY1)])
    d.label_h(71, "INIT", CY1)
    d.path([(mx + W, CY1), (ix, CY1)])
    d.label_h((mx + W + ix) / 2, "RBM INSTALL", CY1)
    d.path([(ix, 212), (mx + W, 212)])
    d.label_h((mx + W + ix) / 2, "RBM UNINSTALL", 212, side="below")
    # apply brings a missing service straight up, over INACTIVE, into the top of ACTIVE
    d.path([(mx + W / 2, ROW1), (mx + W / 2, 64), (ax + 20, 64), (ax + 20, ROW1)], color="accent")
    d.label_h((mx + W / 2 + ax + 20) / 2, "RBM APPLY", 64, color="accent")
    # INACTIVE and ACTIVE
    d.path([(ix + W, CY1), (ax, CY1)])
    d.label_h((ix + W + ax) / 2, "START · BOOT", CY1)
    d.path([(ax, 212), (ix + W, 212)])
    d.label_h((ix + W + ax) / 2, "RBM STOP", 212, side="below")
    # apply on a running service
    d.path([(ax + 56, ROW1), (ax + 56, 100), (ax + 112, 100), (ax + 112, ROW1)])
    d.label_h(ax + 84, "APPLY RESTARTS", 100)
    # ACTIVE and RESTARTING
    d.path([(ax + 48, ROW1 + H), (rx + 48, ROW2)])
    d.label_v((ROW1 + H + ROW2) / 2, "ON FAILURE", rx + 48, side="left")
    d.path([(rx + 88, ROW2), (ax + 88, ROW1 + H)])
    d.label_v((ROW1 + H + ROW2) / 2, "UP AGAIN", rx + 88)
    # RESTARTING and FAILED
    d.path([(rx + W, CY2), (fx, CY2)])
    d.label_h((rx + W + fx) / 2, "START LIMIT", CY2)
    # ACTIVE and FAILED, around RESTARTING
    d.path([(ax + W, 164), (fx + 91, 164), (fx + 91, ROW2)])
    d.label_h((ax + W + fx + 91) / 2, "NO RESTART", 164)
    d.path([(fx + 45, ROW2), (fx + 45, 196), (ax + W, 196)])
    d.label_h((ax + W + fx + 45) / 2, "RBM RESTART", 196)
    # nodes
    d.dot(48, CY1)
    state(d, mx, ROW1, "MISSING", "unit file not in place")
    state(d, ix, ROW1, "INACTIVE", "installed, not running")
    state(d, ax, ROW1, "ACTIVE", "running since …", kind="focal")
    state(d, rx, ROW2, "RESTARTING", "the manager starts it")
    state(d, fx, ROW2, "FAILED", "how its last run ended")
    d.legend([("focal", "ACTIVE: up and running")])
    return d


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "docs/diagrams"
    draw().write(
        out,
        "lifecycle",
        "A service as rbm status sees it",
        "rbm status shows a service as MISSING, INACTIVE, ACTIVE, RESTARTING or FAILED. rbm apply brings a missing service up or"
        " restarts a running one, rbm stop and rbm uninstall bring it back, a service that exits is restarted until the start"
        " limit is hit, and rbm restart brings a failed one up. Below, a terminal: rbm status with a service in each state.",
        "State machine · the life of a service",
    )
