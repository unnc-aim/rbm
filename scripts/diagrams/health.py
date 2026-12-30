"""Health checks: starting, healthy and unhealthy, as Docker counts them."""

import html
import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from dd import MONO, SANS, Diagram, _rgba  # noqa: E402


def state(d, x, y, w, name, sub, *, kind="backend"):
    """A state: rounded by 8, a STATE tag, its name and what it means."""
    h = 80
    cx = x + w / 2
    if len(sub) * 5.58 > w - 12:
        d.problems.append(f"sub {sub!r} is too wide for a {w}px state")
    for dark in (False, True):
        c = d.colors(dark)
        focal = kind == "focal"
        fill, stroke = (c["accent_tint"], c["accent"]) if focal else (c["node"], c["ink"])
        tag_stroke = _rgba(c["accent_rgb"], 0.50) if focal else _rgba(c["ink_rgb"], 0.40)
        tag_fill = c["accent"] if focal else c["ink"]
        d._add("nodes", dark, f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="8" fill="{c["paper"]}"/>')
        d._add("nodes", dark, f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="8" fill="{fill}" stroke="{stroke}" stroke-width="1"/>')
        d._add("nodes", dark, f'<rect x="{x + 8}" y="{y + 8}" width="36" height="12" rx="2" fill="transparent" stroke="{tag_stroke}" stroke-width="0.8"/>')
        d._add("nodes", dark, f'<text x="{x + 26}" y="{y + 17}" fill="{tag_fill}" font-size="7" font-family="{MONO}" text-anchor="middle" letter-spacing="0.08em">STATE</text>')
        d._add("nodes", dark, f'<text x="{cx:g}" y="{y + 46}" fill="{c["ink"]}" font-size="12" font-weight="600" font-family="{SANS}" text-anchor="middle">{html.escape(name)}</text>')
        d._add("nodes", dark, f'<text x="{cx:g}" y="{y + 60}" fill="{c["muted"]}" font-size="9" font-family="{MONO}" text-anchor="middle">{html.escape(sub)}</text>')


def draw():
    d = Diagram(960, 364)
    row, cy = 120, 160
    sx, sw = 120, 176         # starting
    hx = sx + sw + 96         # healthy
    ux = hx + sw + 96         # unhealthy
    uw = 216
    # the start
    d.path([(62, cy), (sx, cy)])
    d.label_h((62 + sx) / 2, "STARTED", cy)
    # a failure inside start_period changes nothing
    d.path([(sx + 59, row), (sx + 59, 68), (sx + 118, 68), (sx + 118, row)])
    d.label_h(sx + sw / 2, "NOT COUNTED", 68)
    # starting to healthy, and back from unhealthy
    d.path([(sx + sw, 148), (hx, 148)], color="accent")
    d.label_h((sx + sw + hx) / 2, "ONE RUN PASSES", 148, color="accent")
    d.path([(ux, 172), (hx + sw, 172)])
    d.label_h((ux + hx + sw) / 2, "ONE RUN PASSES", 172, side="below")
    # healthy to unhealthy
    d.path([(hx + sw, 148), (ux, 148)])
    d.label_h((ux + hx + sw) / 2, "RETRIES FAILED", 148)
    # a fatal line, from the start
    d.path([(sx + sw / 2, row + 80), (sx + sw / 2, 264), (ux + uw / 2, 264), (ux + uw / 2, row + 80)])
    d.label_h((sx + sw / 2 + ux + uw / 2) / 2, "A FATAL LINE", 264, side="below")
    # nodes
    d.dot(56, cy)
    state(d, sx, row, sw, "starting", "inside start_period")
    state(d, hx, row, sw, "healthy", "a run passed", kind="focal")
    state(d, ux, row, uw, "unhealthy", "retries runs failed in a row")
    d.legend([("focal", "healthy: what apply waits for")])
    return d


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "docs/diagrams"
    draw().write(
        out,
        "health",
        "Health, as Docker counts it",
        "A service with health checks is starting until a run of its checks passes, then healthy; retries failed runs in a row,"
        " or a line marked log_unhealthy, make it unhealthy, and the next passed run makes it healthy again. A failed run inside"
        " start_period is not counted. rbm apply waits for healthy; status and doctor say it."
        " Below, a terminal: rbm status with its HEALTH column, HEALTHY, UNHEALTHY, a dash and STARTING.",
        "State machine · health checks",
    )
