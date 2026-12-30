#!/usr/bin/env python3
"""Joins the terminal of a diagram under it, into the image the documents show.

    pair.py SLUG…

The diagram is target/diagrams/out/<slug>-diagram.png, as render.sh last
drew it, light and dark; the terminal is docs/diagrams/<slug>-terminal.png,
as screenshots.py drew it, the same one under both: a window as wide as the
diagram less 24px on either side, so that it is pasted as it was drawn. The
two are written at 2 into docs/diagrams/<slug>.png and <slug>-dark.png, the
terminal 32px under the diagram; a preview at 1 goes under
target/diagrams/out/. A diagram with no terminal is shown as it is.
"""
from __future__ import annotations

import pathlib
import sys

from PIL import Image

ROOT = pathlib.Path(__file__).resolve().parent.parent.parent
DIAGRAMS = ROOT / "docs/diagrams"
OUT = ROOT / "target/diagrams/out"
SIDE, GAP, UNDER = 24, 32, 40  # at 1: the margins around the terminal
SMOOTH = Image.Resampling.LANCZOS


def compose(diagram: Image.Image, terminal: Image.Image | None = None) -> Image.Image:
    """The diagram, and under it the terminal window on the same paper."""
    if terminal is None:
        return diagram
    scale = diagram.width / 960
    side, gap, under = (round(value * scale) for value in (SIDE, GAP, UNDER))
    width = diagram.width - 2 * side
    window = terminal.resize((width, round(terminal.height * width / terminal.width)), SMOOTH)
    image = Image.new("RGB", (diagram.width, diagram.height + gap + window.height + under), diagram.getpixel((0, 0)))
    image.paste(diagram, (0, 0))
    image.paste(window, (side, diagram.height + gap), window)
    return image


def pair(slug: str) -> bool:
    """Joins what is there for one diagram; whether a terminal was there."""
    light, dark = (OUT / f"{slug}{suffix}-diagram.png" for suffix in ("", "-dark"))
    if not light.is_file() or not dark.is_file():
        sys.exit(f"pair.py: {slug} was not rendered; run scripts/diagrams/render.sh {slug}")
    terminal = DIAGRAMS / f"{slug}-terminal.png"
    window = Image.open(terminal).convert("RGBA") if terminal.is_file() else None
    for variant, path in ((light, DIAGRAMS / f"{slug}.png"), (dark, DIAGRAMS / f"{slug}-dark.png")):
        diagram = Image.open(variant).convert("RGB")
        image = compose(diagram, window)
        image.save(path, optimize=True)
        halves = [item.resize((item.width // 2, item.height // 2), SMOOTH) for item in (diagram, window) if item]
        compose(*halves).save(OUT / path.name)
        print(f"{path.relative_to(ROOT)} {image.width // 2}x{image.height // 2}")
    return window is not None


def main() -> int:
    slugs = sys.argv[1:]
    if not slugs:
        sys.exit("usage: pair.py SLUG…")
    for slug in slugs:
        if not pair(slug):
            print(f"{slug}: no {slug}-terminal.png under docs/diagrams; shown without a terminal")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
