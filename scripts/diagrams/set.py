"""rbm set ros2: the DDS variables live in two places, for the services and for the shells."""

import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from dd import Diagram  # noqa: E402


def draw():
    d = Diagram(960, 540)
    d.zone(40, 152, 336, 320, "THE SERVICES")
    d.zone(584, 152, 336, 320, "YOUR SHELLS")
    # the variables, into the file and into the shells
    d.path([(400, 68), (208, 68), (208, 184)], color="accent")
    d.label_v(126, "DECLARED IN", 208, color="accent")
    d.path([(560, 68), (752, 68), (752, 184)], color="accent")
    d.label_v(126, "WRITTEN BY", 752, color="accent")
    # down each column
    d.path([(208, 240), (208, 288)])
    d.label_v(264, "APPLY WRITES", 208)
    d.path([(208, 344), (208, 392)])
    d.label_v(368, "RUNS WITH", 208)
    d.path([(752, 240), (752, 288)])
    d.label_v(264, "WRITES", 752)
    d.path([(752, 344), (752, 392)])
    d.label_v(368, "READ ON START", 752)
    # what doctor compares: the legend says it of both dashed arrows
    d.path([(400, 212), (328, 212)], dash=True)
    d.path([(480, 240), (480, 316), (632, 316)], dash=True)
    # nodes
    d.node(400, 40, 160, 56, "the DDS variables", sub="domain · rmw · localhost", kind="input")
    d.node(400, 184, 160, 56, "rbm doctor", tag="CLI", sub="compares the two")
    d.node(88, 184, 240, 56, "rbm.toml", tag="FILE", sub="[default] environment")
    d.node(88, 288, 240, 56, "unit files", sub="Environment=")
    d.node(88, 392, 240, 56, "the services")
    d.node(632, 184, 240, 56, "rbm set ros2", tag="CLI")
    d.node(632, 288, 240, 56, "startup files", sub=".bashrc · .zshrc · config.fish")
    d.node(632, 392, 240, 56, "a new terminal", sub="ros2 topic list")
    d.legend([("line", "dash", "what rbm doctor compares: this shell with the file")])
    return d


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "docs/diagrams"
    draw().write(
        out,
        "set",
        "The DDS variables, for the services and for the shells",
        "The three DDS variables go two ways: rbm apply writes them from the default table of rbm.toml into the unit files the services"
        " run with, and rbm set ros2 writes them into the startup files every new shell reads. rbm doctor compares this shell's values"
        " with the services'. Below, a terminal: the panel of rbm set, the DDS variables with what the files have, colcon's defaults,"
        " the completion, and the rows that save.",
        "Architecture · rbm set ros2",
    )
