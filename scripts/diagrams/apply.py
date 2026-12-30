"""What rbm apply does, service by service, with the health wait."""

import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from dd import MONO, SANS, html, Diagram  # noqa: E402,F401


def box(d, x, y, w, h, name=None, *, sub=None, lines=None, kind="backend"):
    """A step: a name on one or two lines, and its sublabel, centered."""
    shown = lines or [name]
    block = (len(shown) - 1) * 14 + 10 + (15 if sub else 0)
    base = y + (h - block) / 2 + 10
    for dark in (False, True):
        c = d.colors(dark)
        fill, stroke = (c["node"], c["ink"]) if kind != "oval" else (
            "rgba({},{},{},0.03)".format(*c["ink_rgb"]), "rgba({},{},{},0.30)".format(*c["ink_rgb"]))
        d.layers["nodes"][dark].append(f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{20 if kind == "oval" else 6}" fill="{c["paper"]}"/>')
        d.layers["nodes"][dark].append(f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{20 if kind == "oval" else 6}" fill="{fill}" stroke="{stroke}" stroke-width="1"/>')
        for index, line in enumerate(shown):
            d.layers["nodes"][dark].append(f'<text x="{x + w / 2:g}" y="{base + index * 14:g}" fill="{c["ink"]}" font-size="12" font-weight="600" font-family="{SANS}" text-anchor="middle">{html.escape(line)}</text>')
        if sub:
            d.layers["nodes"][dark].append(f'<text x="{x + w / 2:g}" y="{base + (len(shown) - 1) * 14 + 15:g}" fill="{c["muted"]}" font-size="9" font-family="{MONO}" text-anchor="middle">{html.escape(sub)}</text>')


def draw():
    d = Diagram(960, 696)
    # Connectors first, so the boxes paint over their ends.
    d.path([(400, 96), (400, 116)])
    d.path([(520, 160), (560, 160)])
    d.label_h(540, "NO", 160)
    d.path([(400, 204), (400, 248)])
    d.label_v(226, "YES", 400)
    d.path([(520, 292), (560, 292)])
    d.label_h(540, "NO", 292)
    d.path([(400, 336), (400, 380)])
    d.label_v(358, "YES · LEAVE IT", 400, side="left")
    d.path([(800, 152), (840, 152), (840, 396), (520, 396)])
    d.path([(600, 312), (600, 348), (440, 348), (440, 380)])
    d.path([(400, 436), (400, 472)])
    d.path([(400, 560), (400, 600)], color="accent")
    d.label_v(580, "YES", 400, color="accent")
    d.path([(280, 516), (148, 516), (148, 600)])
    d.label_h(212, "NO", 516)
    # The steps.
    box(d, 280, 40, 240, 56, lines=["Take down what the file", "no longer defines"], sub="only units this file owns")
    d.diamond(400, 160, 240, 88, ["Unit file as the", "file describes it?"])
    box(d, 560, 124, 240, 56, "Write it again", sub="restart it where it runs")
    d.diamond(400, 292, 240, 88, ["Active and enabled", "as the file wants?"])
    box(d, 560, 256, 240, 56, "Start it, enable it", sub="as the file wants")
    box(d, 280, 380, 240, 56, "Wait for each of them", sub="confirm_sec, then until healthy")
    d.diamond(400, 516, 240, 88, ["Up, and healthy?"])
    box(d, 280, 600, 240, 56, "Finished", sub="exit 0 · what stayed up", kind="oval")
    box(d, 40, 600, 216, 56, "Not up, or unhealthy", sub="warning · exit 101", kind="oval")
    return d


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "docs/diagrams"
    draw().write(
        out,
        "apply",
        "What rbm apply does",
        "Flowchart of rbm apply: what the file no longer defines is taken down; a service whose unit file changed gets it again and is restarted,"
        " one not active and enabled as wanted is started; rbm waits until each is up and healthy, and exits with 0 or 101."
        " Below, a terminal: sudo's question, the unit files written, and a service that did not stay up, said with an error.",
        "Flowchart · rbm apply",
    )
