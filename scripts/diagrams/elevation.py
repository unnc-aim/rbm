"""Root and the password: rbm asks only after the plan, and only where someone can answer."""

import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from dd import Diagram  # noqa: E402


def draw():
    d = Diagram(960, 792)
    # rbm apply needs root?
    d.path([(480, 110), (480, 148)])
    d.label_v(129, "RBM APPLY", 480)
    d.path([(560, 196), (680, 196)])
    d.label_h(620, "NO", 196)
    d.path([(480, 244), (480, 292)])
    d.label_v(268, "YES", 480)
    d.path([(480, 348), (480, 380)])
    # whose file?
    d.path([(580, 428), (680, 428)])
    d.label_h(630, "NO", 428)
    d.path([(480, 476), (480, 516)])
    d.label_v(496, "YES", 480)
    # root already?
    d.path([(560, 556), (680, 556)], color="accent")
    d.label_h(620, "YES", 556, color="accent")
    d.path([(480, 596), (480, 636)])
    d.label_v(616, "NO", 480)
    # who can answer?
    d.path([(568, 676), (720, 676), (720, 580)])
    d.label_h(644, "TERMINAL", 676)
    d.path([(480, 716), (480, 756), (800, 756), (800, 580)])
    d.label_h(640, "SUDO_ASKPASS", 756, side="below")
    d.path([(392, 676), (280, 676)])
    d.label_h(336, "NO ONE", 676)
    # nodes
    d.dot(480, 104)
    d.diamond(480, 196, 160, 96, ["Needs root?"])
    d.oval(680, 172, 160, 48, "Runs as anyone", sub="status · list · doctor")
    d.node(380, 292, 200, 56, "", lines=["The plan is made,", "the file's owner checked"])
    d.diamond(480, 428, 200, 96, ["File of root, or", "of who asked?"])
    d.oval(680, 404, 160, 48, "Refused", sub="before any password")
    d.diamond(480, 556, 160, 80, ["Root already?"])
    d.oval(680, 532, 160, 48, "Runs as root", kind="focal")
    d.diamond(480, 676, 176, 80, ["Who can answer?"])
    d.oval(120, 652, 160, 48, "Stops", sub="rerun with sudo")
    return d


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "docs/diagrams"
    draw().write(
        out,
        "elevation",
        "Root, asked for only after the plan",
        "A command that changes the manager needs root. rbm makes the plan and checks who owns the file first, refuses a file"
        " that is neither root's nor the asker's before any password, runs at once where it is root already, and otherwise asks"
        " on the terminal or through sudo askpass; where no one can answer, it stops and says to rerun with sudo."
        " Below, a terminal: rbm apply asking for the password once, and a second run that finds its work done and asks for nothing.",
        "Flowchart · root and the password",
    )
