#!/usr/bin/env python3
"""Says every text of a diagram that leaves its box, or comes too near its edge.

    fit_check.py FILE.html…

Measures what the browser draws, not what the source estimates: every text
against the smallest box around it, with 8px to spare at the sides and 5px
above and below (2px for a tag, 8px along the slanted edges of a diamond),
and everything against the edge of the picture. Needs Playwright and its
browser, as render.sh gives it in its container. Prints one line per text
that fails, and nothing when they all fit.
"""
from __future__ import annotations

import pathlib
import sys

from playwright.sync_api import sync_playwright

MEASURE = """
() => {
  const svg = document.querySelector('svg');
  const view = svg.viewBox.baseVal;
  // SVGRect does not survive as it is, so it is taken apart here.
  const bbox = (el) => { const b = el.getBBox(); return { x: b.x, y: b.y, width: b.width, height: b.height }; };
  const inside = (b, x, y) => x >= b.x && x <= b.x + b.width && y >= b.y && y <= b.y + b.height;
  // Not the arrowheads: their polygons sit in defs, in a box of their own.
  const boxes = [...svg.querySelectorAll('rect, polygon')].filter((el) => !el.closest('defs')).map((el) => {
    const b = bbox(el);
    const style = getComputedStyle(el);
    const stroked = style.stroke !== 'none' && parseFloat(style.strokeWidth) > 0;
    return { b, box: stroked || b.height > 20, diamond: el.tagName === 'polygon' };
  }).filter((s) => s.b.width > 0 && s.b.height > 0 && (s.b.width < view.width || s.b.height < view.height));
  const texts = [];
  for (const text of svg.querySelectorAll('text')) {
    const b = bbox(text);
    if (!b.width || !b.height) continue;
    let box = null;
    for (const candidate of boxes) {
      if (!candidate.box || !inside(candidate.b, b.x + b.width / 2, b.y + b.height / 2)) continue;
      if (!box || candidate.b.width * candidate.b.height < box.b.width * box.b.height) box = candidate;
    }
    const slack = { left: Infinity, right: Infinity, top: Infinity, bottom: Infinity };
    if (box) {
      const { x, y, width, height } = box.b;
      if (box.diamond) {
        // The slanted edges, at the rows of the text's top and of its bottom.
        const middle = x + width / 2;
        for (const row of [b.y, b.y + b.height]) {
          const half = (width / 2) * (1 - Math.abs(row - (y + height / 2)) / (height / 2));
          slack.left = Math.min(slack.left, b.x - (middle - half));
          slack.right = Math.min(slack.right, (middle + half) - (b.x + b.width));
        }
      } else {
        slack.left = b.x - x;
        slack.right = x + width - (b.x + b.width);
        slack.top = b.y - y;
        slack.bottom = y + height - (b.y + b.height);
      }
    }
    texts.push({
      text: text.textContent, box, slack,
      edge: { left: b.x, right: view.width - (b.x + b.width), top: b.y, bottom: view.height - (b.y + b.height) },
    });
  }
  const shapes = boxes.map((s) => s.b);
  const frame = {
    left: Math.min(...shapes.map((b) => b.x)),
    right: view.width - Math.max(...shapes.map((b) => b.x + b.width)),
    top: Math.min(...shapes.map((b) => b.y)),
    bottom: view.height - Math.max(...shapes.map((b) => b.y + b.height)),
  };
  return { texts, frame };
}
"""


def check(path: pathlib.Path) -> list[str]:
    """What fails in one diagram, a line each."""
    findings = []
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch()
        try:
            page = browser.new_page()
            page.goto(path.resolve().as_uri(), wait_until="load")
            page.evaluate("document.fonts.ready")
            result = page.evaluate(MEASURE)
        finally:
            browser.close()
    for item in result["texts"]:
        box, slack = item["box"], item["slack"]
        where = f"{path.name}: {item['text']!r}"
        if box:
            tag = box["b"]["height"] <= 14
            if box["diamond"]:
                sides = {"left": 8, "right": 8}
            elif tag:
                sides = {"left": 2, "right": 2}
            else:
                sides = {"left": 8, "right": 8, "top": 5, "bottom": 5}
            for side, least in sides.items():
                if slack[side] < least:
                    findings.append(f"{where} is {slack[side]:.1f}px from the {side} of its box, needs {least}")
        for side, least in (("left", 16), ("right", 16), ("top", 8), ("bottom", 8)):
            if item["edge"][side] < least:
                findings.append(f"{where} is {item['edge'][side]:.1f}px from the {side} of the picture, needs {least}")
    for side, least in (("left", 16), ("right", 16), ("top", 8), ("bottom", 8)):
        if result["frame"][side] < least:
            findings.append(f"{path.name}: a shape is {result['frame'][side]:.1f}px from the {side} of the picture, needs {least}")
    return findings


def main() -> int:
    findings = [line for name in sys.argv[1:] for line in check(pathlib.Path(name))]
    print("\n".join(findings) if findings else "fit: ok")
    return 1 if findings else 0


if __name__ == "__main__":
    raise SystemExit(main())
