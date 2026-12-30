"""Overview: one file becomes services of the machine."""

import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from dd import Diagram  # noqa: E402


def draw():
    d = Diagram(960, 304)
    d.zone(520, 48, 400, 104, "THE MACHINE")
    d.path([(200, 92), (280, 92)], color="accent")
    d.label_h(240, "DECLARES", 92, color="accent")
    d.path([(440, 92), (544, 92)])
    d.label_h(492, "WRITES · STARTS", 92)
    d.path([(720, 100), (760, 100)])
    d.label_h(740, "RUNS", 100)
    d.path([(632, 128), (632, 208)], dash=True)
    d.label_v(168, "STATE · LOGS", 632)
    d.path([(120, 208), (120, 120)])
    d.label_v(164, "WRITES", 120)
    d.node(40, 64, 160, 56, "rbm.toml", tag="FILE", sub="one per workspace", kind="focal")
    d.node(280, 64, 160, 56, "rbm apply", tag="CLI", sub="in line with the file")
    d.node(544, 72, 176, 56, "systemd · launchd", tag="MANAGER", sub="unit files · plists")
    d.node(760, 72, 152, 56, "the services", tag="SERVICE", sub="boot · restart")
    d.node(40, 208, 160, 56, "rbm init · add", tag="CLI", sub="write the file")
    d.node(520, 208, 400, 56, "rbm status · logs · doctor", tag="CLI", sub="what the services are doing")
    return d


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "docs/diagrams"
    draw().write(
        out,
        "overview",
        "One file becomes services of the machine",
        "rbm.toml declares the services; rbm apply writes their unit files or plists and systemd or launchd runs them from boot;"
        " rbm init and rbm add write the file, and rbm status, logs and doctor read what the services are doing."
        " Below, a terminal: rbm apply asks for the password and writes the unit files, and rbm status lists the services.",
        "Architecture · rbm.toml to the services",
    )
