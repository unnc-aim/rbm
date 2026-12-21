#!/usr/bin/env python3
"""Drive a real shell through a pseudo-terminal: type a line, press keys.

    press.py bash|zsh|fish KEYS

KEYS is what to send: `<tab>` and `<enter>` stand for those keys, and every
other character is typed as it is. The shell is started the way a user opens
it, interactive and with its startup files, in the current directory and with
the environment it inherits. What the terminal showed after the prompt had
appeared is printed, escape sequences included.
"""
import fcntl
import os
import pty
import re
import select
import struct
import sys
import termios
import time

# bash comes up as a login shell, which is where the distributions load
# bash-completion from.
SHELLS = {"bash": ["bash", "-l", "-i"],
          "zsh": ["zsh", "-i"], "fish": ["fish", "-i"]}
KEYS = ("<tab>", "<enter>")

# Seconds of silence after which the terminal is taken as done: once the
# prompt has appeared, after a key that changes the line, and after a run of
# ordinary characters.
SETTLED = {"start": 0.8, "key": 0.5, "text": 0.1}
LIMIT = 15.0

# What a terminal answers when a shell asks what it can do, here as an xterm.
# fish asks before it shows its first prompt, and waits for the answers.
ANSWERS = [
    # The keyboard protocol: none.
    (b"\x1b[?u", b"\x1b[?0u"),
    # The name and the version.
    (b"\x1b[>0q", b"\x1bP>| xterm(380)\x1b\\"),
    # The background color.
    (b"\x1b]11;?\x1b\\", b"\x1b]11;rgb:1c1c/1c1c/1c1c\x1b\\"),
    # What the terminal is.
    (b"\x1b[0c", b"\x1b[?1;2c"),
]
# A request for a terminfo capability, named in hexadecimal, is declined.
CAPABILITY = re.compile(rb"\x1bP\+q[0-9a-f]+\x1b\\\\")


def read(fd, idle):
    """Read until the terminal has been silent for `idle` seconds."""
    output = b""
    silent = 0.0
    deadline = time.monotonic() + LIMIT
    while silent < idle and time.monotonic() < deadline:
        ready, _, _ = select.select([fd], [], [], 0.02)
        if not ready:
            silent += 0.02
            continue
        silent = 0.0
        try:
            chunk = os.read(fd, 65536)
        except OSError:
            break
        if not chunk:
            break
        output += chunk
        for question, answer in ANSWERS:
            if question in chunk:
                os.write(fd, answer)
        if CAPABILITY.search(chunk):
            os.write(fd, b"\x1bP0+r\x1b\\")
    return output


def keystrokes(typed):
    """Split KEYS into one write per key; a run of plain characters is one."""
    while typed:
        if typed.startswith(KEYS[0]):
            yield b"\t", "key"
            typed = typed[len(KEYS[0]):]
        elif typed.startswith(KEYS[1]):
            yield b"\r", "key"
            typed = typed[len(KEYS[1]):]
        else:
            end = 0
            while typed[end:] and not typed.startswith(KEYS, end):
                end += 1
            yield typed[:end].encode(), "text"
            typed = typed[end:]


def main():
    if len(sys.argv) != 3 or sys.argv[1] not in SHELLS:
        sys.exit(__doc__)
    shell, typed = sys.argv[1:]
    pid, fd = pty.fork()
    if pid == 0:
        os.execvp(SHELLS[shell][0], SHELLS[shell])
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 110, 0, 0))
    read(fd, SETTLED["start"])  # the start-up messages and the prompt
    shown = b""
    for key, kind in keystrokes(typed):
        os.write(fd, key)
        shown += read(fd, SETTLED[kind])
    try:
        os.kill(pid, 9)
        os.waitpid(pid, 0)
    except OSError:
        pass
    sys.stdout.buffer.write(shown)
    sys.stdout.buffer.flush()


if __name__ == "__main__":
    main()
