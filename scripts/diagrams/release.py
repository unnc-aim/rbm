"""Release: from a commit on develop, or a tag, to what users install."""

import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from dd import Diagram  # noqa: E402


def draw():
    d = Diagram(960, 544)
    d.zone(40, 48, 280, 360, "GITHUB ACTIONS")
    d.path([(280, 100), (640, 100)])
    d.label_h(460, "PUBLISHES", 100)
    d.path([(280, 188), (640, 188)], color="accent")
    d.label_h(460, "PUBLISHES", 188, color="accent")
    d.path([(700, 216), (700, 276), (280, 276)])
    d.label_h(480, "SHA256SUMS", 276)
    d.path([(740, 216), (740, 364), (280, 364)])
    d.label_h(480, "PACKAGES", 364)
    d.path([(780, 216), (780, 476), (280, 476)], dash=True)
    d.label_h(480, "BY HAND", 476)
    d.node(80, 72, 200, 56, "Beta workflow", tag="WORKFLOW", sub="every push to develop")
    d.node(80, 160, 200, 56, "Release workflow", tag="WORKFLOW", sub="a tag v*, or by hand")
    d.node(80, 248, 200, 56, "Homebrew workflow", tag="WORKFLOW", sub="the tap's formula")
    d.node(80, 336, 200, 56, "Repository workflow", tag="WORKFLOW", sub="apt and dnf on Pages, signed")
    d.node(640, 72, 240, 56, "pre-release", tag="RELEASE", sub="v0.1.2-beta.N · x64 · arm64", kind="store")
    d.node(640, 160, 240, 56, "GitHub Release", tag="RELEASE", sub="tarballs · packages · SHA256SUMS", kind="focal")
    d.node(80, 448, 200, 56, "AUR", tag="EXTERNAL", sub="by hand, from the Arch package", kind="external")
    return d


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "docs/diagrams"
    draw().write(
        out,
        "release",
        "From a commit to what users install",
        "Every push to develop runs the Beta workflow, which publishes a pre-release for x64 and arm64; a tag runs the Release workflow,"
        " which publishes the GitHub Release with its tarballs, packages and SHA256SUMS. The Homebrew workflow takes the checksums for the tap's formula,"
        " the Repository workflow the packages for apt and dnf on GitHub Pages, and the AUR package is updated by hand."
        " Below, a terminal: rbm upgrade --dry-run, what the latest beta and the latest release would change.",
        "Architecture · release",
    )
