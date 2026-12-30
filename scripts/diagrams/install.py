"""Install: where the installer puts rbm, and what it asks on the way."""

import os
import sys

sys.path.insert(0, os.path.dirname(__file__))
from dd import Diagram  # noqa: E402

CX, DW = 432, 288  # the column of the questions, and how wide each one is
LEFT, RIGHT = 40, 716  # the columns of the ends


def draw():
    d = Diagram(960, 616)
    # Down the column of the questions.
    for top in (128, 240, 352, 464):
        d.path([(CX, top), (CX, top + 24)])
    d.label_v(140, "YES", CX + 8)
    d.label_v(252, "NO", CX + 8)
    d.label_v(364, "NO", CX + 8)
    d.label_v(476, "NO", CX + 8)
    # The ends on the left.
    d.path([(CX - DW / 2, 84), (LEFT + 200, 84)])
    d.label_h(264, "NO", 84)
    d.path([(CX - DW / 2, 308), (LEFT + 200, 308)], color="accent")
    d.label_h(264, "YES", 308, color="accent")
    d.path([(CX - DW / 2, 420), (272, 420), (272, 356), (140, 356), (140, 332)])
    d.label_v(392, "YES", 272, side="left")
    d.path([(CX - DW / 2, 532), (LEFT + 200, 532)])
    d.label_h(264, "NO", 532)
    # The end on the right: --user at once, or the fallback after no password.
    d.path([(CX + DW / 2, 196), (640, 196), (640, 484), (816, 484), (816, 508)])
    d.label_h(588, "YES", 196)
    d.path([(CX + DW / 2, 532), (RIGHT, 532)])
    d.label_h(622, "YES", 532)
    # The questions.
    d.diamond(CX, 84, DW, 88, ["The plan is shown.", "Proceed?"])
    d.diamond(CX, 196, DW, 88, ["--user on the line?"])
    d.diamond(CX, 308, DW, 88, ["Root already, or sudo", "needs no password?"])
    d.diamond(CX, 420, DW, 88, ["Three tries at most:", "a password came?"])
    d.diamond(CX, 532, DW, 88, ["No password for sudo:", "the current user instead?"])
    # The ends.
    d.oval(LEFT, 60, 200, 48, "Aborted: nothing changed")
    d.oval(LEFT, 284, 200, 48, "Installed for all users", sub="/usr/local/bin", kind="focal")
    d.oval(LEFT, 508, 200, 48, "Aborted: nothing changed")
    d.oval(RIGHT, 508, 200, 48, "Installed for this user", sub="~/.local/bin")
    return d


if __name__ == "__main__":
    out = sys.argv[1] if len(sys.argv) > 1 else "docs/diagrams"
    draw().write(
        out,
        "install",
        "Where rbm is installed",
        "The installer downloads the release and checks SHA256SUMS, shows its plan and asks once whether to proceed; with --user it installs"
        " under ~/.local/bin, for all users it needs root or a password for sudo, and where no password comes it offers the current user instead."
        " Below, a terminal: the installer downloads the release, shows its plan, asks once and says what it installed.",
        "Flowchart · install.sh",
    )
