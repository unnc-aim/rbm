"""Drawing helpers for the rbm diagrams, in the grammar of the diagram-design
skill: nodes, arrows with their labels, zones and legends, for the light and the
dark skin of the shipped style guide.

A diagram is a Python function that adds shapes to a `Diagram` and calls
`write()`, which writes `<slug>.html` and `<slug>-dark.html`.
"""

from __future__ import annotations

import html
import pathlib

LIGHT = {
    "paper": "#f5f5f5",
    "ink": "#2d3142",
    "ink_rgb": (45, 49, 66),
    "muted": "#4f5d75",
    "muted_rgb": (79, 93, 117),
    "soft": "#5a6580",
    "accent": "#bf4520",
    "accent_rgb": (191, 69, 32),
    "accent_tint": "rgba(191,69,32,0.08)",
    "link": "#2e5aa8",
    "node": "#ffffff",
}
DARK = {
    "paper": "#2d3142",
    "ink": "#f5f5f5",
    "ink_rgb": (245, 245, 245),
    "muted": "#bfc0c0",
    "muted_rgb": (191, 192, 192),
    "soft": "#949eb2",
    "accent": "#f08a59",
    "accent_rgb": (240, 138, 89),
    "accent_tint": "rgba(240,138,89,0.10)",
    "link": "#739fdf",
    "node": "rgba(245,245,245,0.04)",
}

SANS = "'Geist', system-ui, sans-serif"
MONO = "'Geist Mono', ui-monospace, monospace"
SERIF = "'Instrument Serif', 'Noto Serif', serif"

# What a character is wide, in em, as the style guide budgets it.
NAME_EM = 0.60
SUB_EM = 0.62
LABEL_EM = 0.62


def _rgba(rgb: tuple[int, int, int], alpha: float) -> str:
    return "rgba({},{},{},{})".format(*rgb, alpha)


def label_width(text: str) -> int:
    """The mask of an arrow label: 8px mono, tracked 0.06em, 4px either side."""
    return int(len(text) * LABEL_EM * 8 * 1.06 + 8) // 2 * 2


def rounded(points, hops=(), r=8.0) -> str:
    """The path through `points`: straight runs, a quarter arc of radius `r`
    at every bend (as a quadratic curve), and a hop where a run meets a
    crossing named in `hops`: an x on a horizontal run, a y on a vertical."""
    hops = list(hops)
    x0, y0 = points[0]
    out = [f"M {x0:g} {y0:g}"]
    for index in range(1, len(points)):
        (px, py), (x, y) = points[index - 1], points[index]
        horizontal = py == y
        start, end = (px, x) if horizontal else (py, y)
        sign = 1 if end > start else -1
        length = abs(end - start)
        before = min(r, length / 2) if index > 1 else 0
        after = min(r, length / 2) if index < len(points) - 1 else 0
        a = start + sign * before
        b = end - sign * after
        crossings = sorted((h for h in hops if min(a, b) + r < h < max(a, b) - r), reverse=sign < 0)
        for h in crossings:
            if horizontal:
                out.append(f"L {h - sign * r:g} {y:g}")
                out.append(f"a {r:g} {r:g} 0 0,{1 if sign > 0 else 0} {sign * 2 * r:g} 0")
            else:
                out.append(f"L {x:g} {h - sign * r:g}")
                out.append(f"a {r:g} {r:g} 0 0,{0 if sign > 0 else 1} 0 {sign * 2 * r:g}")
        if horizontal:
            out.append(f"L {b:g} {y:g}")
        else:
            out.append(f"L {x:g} {b:g}")
        if index < len(points) - 1:
            (nx, ny) = points[index + 1]
            next_horizontal = ny == y
            nstart, nend = (x, nx) if next_horizontal else (y, ny)
            nsign = 1 if nend > nstart else -1
            na = nstart + nsign * min(r, abs(nend - nstart) / 2)
            if next_horizontal:
                out.append(f"Q {x:g} {y:g} {na:g} {y:g}")
            else:
                out.append(f"Q {x:g} {y:g} {x:g} {na:g}")
    return " ".join(out)


class Diagram:
    """The shapes of one diagram, for both skins, in the order they paint:
    zones, then connectors with their labels, then nodes, then the legend."""

    def __init__(self, width: int, height: int) -> None:
        self.width = width
        self.height = height
        self.layers = {name: {False: [], True: []} for name in ("zones", "arrows", "nodes", "legend")}
        self.problems: list[str] = []

    @staticmethod
    def colors(dark: bool) -> dict:
        return DARK if dark else LIGHT

    def _add(self, layer: str, dark: bool, markup: str) -> None:
        self.layers[layer][dark].append(markup)

    # zones ------------------------------------------------------------------
    def zone(self, x, y, w, h, label, *, dashed=False):
        """A boundary: a 2% wash, a hairline, and its eyebrow on the border."""
        label_w = int(len(label) * 5.4 + 8)
        for dark in (False, True):
            c = self.colors(dark)
            ink = c["ink_rgb"]
            dash = ' stroke-dasharray="6,3"' if dashed else ""
            self._add("zones", dark, f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="8" fill="{_rgba(ink, 0.02)}" stroke="{_rgba(ink, 0.20 if dashed else 0.10)}" stroke-width="0.8"{dash}/>')
            self._add("zones", dark, f'<rect x="{x + 8}" y="{y + 4}" width="{label_w}" height="12" rx="2" fill="{c["paper"]}"/>')
            self._add("zones", dark, f'<text x="{x + 8 + label_w / 2:g}" y="{y + 13}" fill="{c["soft"]}" font-size="7" font-family="{MONO}" text-anchor="middle" letter-spacing="0.14em">{html.escape(label)}</text>')

    # connectors -------------------------------------------------------------
    def path(self, points, *, color="muted", width=1.2, dash=False, head=True, hops=()):
        """A connector through `points`; `head` false draws no arrowhead."""
        for dark in (False, True):
            c = self.colors(dark)
            stroke = {"muted": c["muted"], "accent": c["accent"], "ink": c["ink"], "link": c["link"], "soft": c["soft"]}[color]
            marker = {"muted": "arrow", "accent": "arrow-accent", "link": "arrow-link", "ink": "arrow", "soft": "arrow"}[color]
            dashing = ' stroke-dasharray="4,3"' if dash else ""
            end = f' marker-end="url(#{marker})"' if head else ""
            self._add("arrows", dark, f'<path d="{rounded(points, hops)}" fill="none" stroke="{stroke}" stroke-width="{width}"{dashing}{end}/>')

    def label_h(self, x, text, y, *, color="muted", side="above"):
        """A label centered at `x` over (or under) a horizontal stroke at `y`."""
        w = label_width(text)
        mask_y = y - 20 if side == "above" else y + 8
        base = y - 11 if side == "above" else y + 17
        for dark in (False, True):
            c = self.colors(dark)
            fill = c["accent"] if color == "accent" else c["muted"]
            self._add("arrows", dark, f'<rect x="{x - w / 2:g}" y="{mask_y}" width="{w}" height="12" rx="2" fill="{c["paper"]}"/>')
            self._add("arrows", dark, f'<text x="{x:g}" y="{base}" fill="{fill}" font-size="8" font-family="{MONO}" text-anchor="middle" letter-spacing="0.06em">{html.escape(text)}</text>')

    def label_v(self, y, text, x, *, color="muted", side="right"):
        """A label centered at `y` beside a vertical stroke at `x`."""
        w = label_width(text)
        mask_x = x + 8 if side == "right" else x - 8 - w
        for dark in (False, True):
            c = self.colors(dark)
            fill = c["accent"] if color == "accent" else c["muted"]
            self._add("arrows", dark, f'<rect x="{mask_x:g}" y="{y - 6:g}" width="{w}" height="12" rx="2" fill="{c["paper"]}"/>')
            self._add("arrows", dark, f'<text x="{mask_x + w / 2:g}" y="{y + 3:g}" fill="{fill}" font-size="8" font-family="{MONO}" text-anchor="middle" letter-spacing="0.06em">{html.escape(text)}</text>')

    # nodes ------------------------------------------------------------------
    def node(self, x, y, w, h, name, *, tag=None, sub=None, kind="backend", lines=None):
        """A box of the kind: focal, backend, store, external, input, optional
        (a backend one, dashed). `lines` is a name over two lines."""
        if lines is None and len(name) * NAME_EM * 12 > w - 16:
            self.problems.append(f"{name!r} is {len(name) * NAME_EM * 12:.0f}px wide in a {w}px box")
        if lines and max(len(line) for line in lines) * NAME_EM * 12 > w - 16:
            self.problems.append(f"{lines!r} is too wide for a {w}px box")
        if sub and len(sub) * SUB_EM * 9 > w - 12:
            self.problems.append(f"sub {sub!r} is too wide for a {w}px box")
        cx = x + w / 2
        tw = max(28, int(len(tag) * 4.9 + 10) // 2 * 2) if tag else 0
        if tag and sub:
            # The tag, the name and the sublabel as one block, 42px tall, the
            # same way above as below it.
            if h < 52:
                self.problems.append(f"{name!r} with a tag and a sublabel needs 52px, has {h}px")
            tag_y = y + round((h - 42) / 2)
            name_y = tag_y + 26
            sub_y = name_y + 14
        elif tag:
            # The tag where the style guide puts it, the name under it, centered.
            tag_y = y + 8
            name_y = (tag_y + 12 + y + h) / 2 + 4
            sub_y = name_y + 14
        else:
            tag_y = y + 8
            name_y = y + h / 2 - 4 if sub else y + h / 2 + 5
            sub_y = name_y + 14
        for dark in (False, True):
            c = self.colors(dark)
            ink, muted, soft, accent = c["ink"], c["muted"], c["soft"], c["accent"]
            ink_rgb, muted_rgb, accent_rgb = c["ink_rgb"], c["muted_rgb"], c["accent_rgb"]
            if kind == "focal":
                fill, stroke, stroke_w = c["accent_tint"], accent, 1
            elif kind in ("backend", "optional"):
                fill, stroke, stroke_w = c["node"], ink, 1
            elif kind == "store":
                fill, stroke, stroke_w = _rgba(ink_rgb, 0.05), muted, 0.8
            elif kind == "external":
                fill, stroke, stroke_w = _rgba(ink_rgb, 0.03), _rgba(ink_rgb, 0.30), 1
            elif kind == "input":
                fill, stroke, stroke_w = _rgba(muted_rgb, 0.10), soft, 1
            else:
                raise ValueError(kind)
            dash = ' stroke-dasharray="4,3"' if kind == "optional" else ""
            self._add("nodes", dark, f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="6" fill="{c["paper"]}"/>')
            self._add("nodes", dark, f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="6" fill="{fill}" stroke="{stroke}" stroke-width="{stroke_w}"{dash}/>')
            if tag:
                tag_stroke = _rgba(accent_rgb, 0.50) if kind == "focal" else _rgba(ink_rgb, 0.40)
                tag_fill = accent if kind == "focal" else ink
                self._add("nodes", dark, f'<rect x="{x + 8}" y="{tag_y:g}" width="{tw}" height="12" rx="2" fill="transparent" stroke="{tag_stroke}" stroke-width="0.8"/>')
                self._add("nodes", dark, f'<text x="{x + 8 + tw / 2:g}" y="{tag_y + 9:g}" fill="{tag_fill}" font-size="7" font-family="{MONO}" text-anchor="middle" letter-spacing="0.08em">{html.escape(tag)}</text>')
            shown = lines if lines else [name]
            top = name_y - (len(shown) - 1) * 7
            for index, line in enumerate(shown):
                self._add("nodes", dark, f'<text x="{cx:g}" y="{top + index * 14:g}" fill="{ink}" font-size="12" font-weight="600" font-family="{SANS}" text-anchor="middle">{html.escape(line)}</text>')
            if sub:
                self._add("nodes", dark, f'<text x="{cx:g}" y="{sub_y:g}" fill="{muted}" font-size="9" font-family="{MONO}" text-anchor="middle">{html.escape(sub)}</text>')

    def diamond(self, cx, cy, w, h, lines, *, kind="backend"):
        """A decision: the lines of its question, over one or two rows."""
        half_w, half_h = w / 2, h / 2
        if max(len(line) for line in lines) * NAME_EM * 12 > w - 32:
            self.problems.append(f"{lines!r} is too wide for a {w}px diamond")
        top = cy - (len(lines) - 1) * 7 + 4
        for dark in (False, True):
            c = self.colors(dark)
            fill, stroke = (c["accent_tint"], c["accent"]) if kind == "focal" else (c["node"], c["ink"])
            points = f"{cx},{cy - half_h:g} {cx + half_w:g},{cy} {cx},{cy + half_h:g} {cx - half_w:g},{cy}"
            self._add("nodes", dark, f'<polygon points="{points}" fill="{c["paper"]}"/>')
            self._add("nodes", dark, f'<polygon points="{points}" fill="{fill}" stroke="{stroke}" stroke-width="1"/>')
            for index, line in enumerate(lines):
                self._add("nodes", dark, f'<text x="{cx:g}" y="{top + index * 14:g}" fill="{c["ink"]}" font-size="12" font-weight="600" font-family="{SANS}" text-anchor="middle">{html.escape(line)}</text>')

    def oval(self, x, y, w, h, name, *, sub=None, kind="external"):
        """A start or an end."""
        if len(name) * NAME_EM * 12 > w - 16:
            self.problems.append(f"{name!r} is too wide for a {w}px oval")
        cx = x + w / 2
        name_y = y + h / 2 - 4 if sub else y + h / 2 + 5
        for dark in (False, True):
            c = self.colors(dark)
            fill, stroke = (c["accent_tint"], c["accent"]) if kind == "focal" else (_rgba(c["ink_rgb"], 0.03), _rgba(c["ink_rgb"], 0.30))
            self._add("nodes", dark, f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="20" fill="{c["paper"]}"/>')
            self._add("nodes", dark, f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="20" fill="{fill}" stroke="{stroke}" stroke-width="1"/>')
            self._add("nodes", dark, f'<text x="{cx:g}" y="{name_y:g}" fill="{c["ink"]}" font-size="12" font-weight="600" font-family="{SANS}" text-anchor="middle">{html.escape(name)}</text>')
            if sub:
                self._add("nodes", dark, f'<text x="{cx:g}" y="{name_y + 14:g}" fill="{c["muted"]}" font-size="9" font-family="{MONO}" text-anchor="middle">{html.escape(sub)}</text>')

    def dot(self, cx, cy, *, end=False):
        """The filled dot a flow starts from, or the ringed one it ends at."""
        for dark in (False, True):
            c = self.colors(dark)
            if end:
                self._add("nodes", dark, f'<circle cx="{cx}" cy="{cy}" r="8" fill="none" stroke="{c["ink"]}" stroke-width="1"/>')
                self._add("nodes", dark, f'<circle cx="{cx}" cy="{cy}" r="5" fill="{c["ink"]}"/>')
            else:
                self._add("nodes", dark, f'<circle cx="{cx}" cy="{cy}" r="6" fill="{c["ink"]}"/>')

    def text(self, x, y, s, *, size=8, color="muted", family="mono", anchor="start", spacing=None, weight=None):
        """Free text: an eyebrow, a tier tag, an aside."""
        for dark in (False, True):
            c = self.colors(dark)
            font = {"mono": MONO, "sans": SANS, "serif": SERIF}[family]
            extra = ""
            if spacing:
                extra += f' letter-spacing="{spacing}"'
            if weight:
                extra += f' font-weight="{weight}"'
            self._add("nodes", dark, f'<text x="{x:g}" y="{y:g}" fill="{c[color]}" font-size="{size:g}" font-family="{font}" text-anchor="{anchor}"{extra}>{html.escape(s)}</text>')

    # legend -----------------------------------------------------------------
    def legend(self, items, y=None):
        """A strip under a hairline at the bottom: (kind, text), where kind is
        a node kind, `oval`, or `line` with a style: accent, dash or plain."""
        y = self.height - 36 if y is None else y
        for dark in (False, True):
            c = self.colors(dark)
            self._add("legend", dark, f'<line x1="40" y1="{y - 12}" x2="{self.width - 40}" y2="{y - 12}" stroke="{_rgba(c["ink_rgb"], 0.10)}" stroke-width="0.8"/>')
            self._add("legend", dark, f'<text x="40" y="{y + 3}" fill="{c["muted"]}" font-size="8" font-family="{MONO}" letter-spacing="0.18em">LEGEND</text>')
            x = 120
            for item in items:
                kind = item[0]
                if kind == "line":
                    style, text = item[1], item[2]
                    stroke = c["accent"] if style == "accent" else c["muted"]
                    dash = ' stroke-dasharray="4,3"' if style == "dash" else ""
                    marker = "" if style == "plain" else f' marker-end="url(#{"arrow-accent" if style == "accent" else "arrow"})"'
                    self._add("legend", dark, f'<line x1="{x}" y1="{y - 1}" x2="{x + 28}" y2="{y - 1}" stroke="{stroke}" stroke-width="1.2"{dash}{marker}/>')
                    x += 36
                else:
                    text = item[1]
                    fill, stroke, width = {
                        "focal": (c["accent_tint"], c["accent"], 1),
                        "backend": (c["node"], c["ink"], 1),
                        "store": (_rgba(c["ink_rgb"], 0.05), c["muted"], 0.8),
                        "external": (_rgba(c["ink_rgb"], 0.03), _rgba(c["ink_rgb"], 0.30), 1),
                        "input": (_rgba(c["muted_rgb"], 0.10), c["soft"], 1),
                        "oval": (_rgba(c["ink_rgb"], 0.03), _rgba(c["ink_rgb"], 0.30), 1),
                    }[kind]
                    self._add("legend", dark, f'<rect x="{x}" y="{y - 6}" width="24" height="12" rx="{20 if kind == "oval" else 2}" fill="{fill}" stroke="{stroke}" stroke-width="{width}"/>')
                    x += 32
                self._add("legend", dark, f'<text x="{x}" y="{y + 3}" fill="{c["muted"]}" font-size="8.5" font-family="{SANS}">{html.escape(text)}</text>')
                x += int(len(text) * 4.9) + 32

    # output -----------------------------------------------------------------
    def svg(self, slug: str, title: str, desc: str, dark: bool) -> str:
        c = self.colors(dark)
        variant = f"{slug}-dark" if dark else slug
        markers = "".join(
            f'<marker id="{name}" markerWidth="8" markerHeight="6" refX="7" refY="3" orient="auto"><polygon points="0 0, 8 3, 0 6" fill="{fill}"/></marker>'
            for name, fill in (("arrow", c["muted"]), ("arrow-accent", c["accent"]), ("arrow-link", c["link"])))
        body = "\n".join(markup for layer in ("zones", "arrows", "nodes", "legend") for markup in self.layers[layer][dark])
        return (
            f'<svg viewBox="0 0 {self.width} {self.height}" xmlns="http://www.w3.org/2000/svg" role="img" aria-labelledby="{variant}-title {variant}-desc">\n'
            f'<title id="{variant}-title">{html.escape(title)}</title>\n'
            f'<desc id="{variant}-desc">{html.escape(desc)}</desc>\n'
            f'<defs>\n{markers}\n</defs>\n\n'
            f'<rect width="100%" height="100%" fill="{c["paper"]}"/>\n\n{body}\n</svg>'
        )

    def write(self, directory, slug: str, title: str, desc: str, eyebrow: str) -> None:
        if self.problems:
            raise SystemExit("\n".join(self.problems))
        directory = pathlib.Path(directory)
        for dark in (False, True):
            c = self.colors(dark)
            page = TEMPLATE
            for key, value in (("[PAPER]", c["paper"]), ("[INK]", c["ink"]), ("[MUTED]", c["muted"]), ("[ACCENT]", c["accent"]),
                               ("[EYEBROW]", html.escape(eyebrow)), ("[TITLE]", html.escape(title)), ("[SVG]", self.svg(slug, title, desc, dark))):
                page = page.replace(key, value)
            (directory / (f"{slug}-dark.html" if dark else f"{slug}.html")).write_text(page)


TEMPLATE = """<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>[TITLE]</title>
  <link href="https://fonts.googleapis.com/css2?family=Instrument+Serif:ital@0;1&family=Geist:wght@400;500;600&family=Geist+Mono:wght@400;500;600&display=swap" rel="stylesheet">
  <style>
    *, *::before, *::after { box-sizing: border-box; margin: 0; padding: 0; }
    :root {
      --color-paper:   [PAPER];
      --color-ink:     [INK];
      --color-muted:   [MUTED];
      --color-accent:  [ACCENT];
      --font-sans:     'Geist', system-ui, sans-serif;
      --font-serif:    'Instrument Serif', 'Noto Serif', serif;
      --font-mono:     'Geist Mono', ui-monospace, monospace;
    }
    body { font-family: var(--font-sans); background: var(--color-paper); color: var(--color-ink); min-height: 100vh; display: flex; align-items: center; justify-content: center; padding: 3rem 2rem; }
    .frame { max-width: 1200px; width: 100%; }
    .diagram-container { width: 100%; overflow-x: auto; }
    .eyebrow { font-family: var(--font-mono); font-size: 0.66rem; font-weight: 500; letter-spacing: 0.18em; text-transform: uppercase; color: var(--color-muted); margin-bottom: 0.5rem; }
    h1 { font-family: var(--font-serif); font-size: clamp(1.5rem, 2.4vw + 0.75rem, 2rem); font-weight: 400; letter-spacing: -0.02em; line-height: 1.15; color: var(--color-ink); margin-bottom: 1.5rem; }
    svg { width: 100%; min-width: 960px; display: block; }
    @media print { .diagram-container { overflow-x: visible; } svg { min-width: 0; } }
  </style>
</head>
<body>
  <div class="frame">
    <p class="eyebrow">[EYEBROW]</p>
    <h1>[TITLE]</h1>
    <div class="diagram-container">
[SVG]
    </div>
  </div>
</body>
</html>
"""
