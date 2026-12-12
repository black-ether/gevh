#!/usr/bin/env python3
"""Drive the demo in a real pty and render the screen with pyte.

Used to verify behaviour the headless bench cannot see: the event loop, redraw scheduling,
key handling and mouse hit-testing. Not part of the deliverable.
"""
import os, pty, select, sys, time, signal
import pyte

def run(bin_path, script, cols=110, rows=34, settle=1.0):
    pid, fd = pty.fork()
    if pid == 0:
        os.environ["TERM"] = "xterm-256color"
        os.execv(bin_path, [bin_path])
    import fcntl, termios, struct
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
    screen = pyte.Screen(cols, rows)
    stream = pyte.ByteStream(screen)
    log = []

    def pump(duration):
        end = time.time() + duration
        while time.time() < end:
            r, _, _ = select.select([fd], [], [], 0.05)
            if fd in r:
                try:
                    data = os.read(fd, 65536)
                except OSError:
                    return False
                if not data:
                    return False
                stream.feed(data)
                # Answer cursor-position queries so inline/alt-screen init both work.
                if b"\x1b[6n" in data:
                    os.write(fd, ("\x1b[%d;%dR" % (screen.cursor.y + 1, screen.cursor.x + 1)).encode())
        return True

    out = []
    pump(settle)
    out.append(("start", dump(screen)))
    for name, payload, wait in script:
        if payload is not None:
            os.write(fd, payload)
        pump(wait)
        out.append((name, dump(screen)))
    try:
        os.write(fd, b"\x03y")
        pump(0.5)
    except OSError:
        pass
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    os.waitpid(pid, 0)
    return out

SEL_FG = "ffd666"  # the selection colour in src/ui.rs

def dump(screen):
    text = "\n".join(line.rstrip() for line in screen.display)
    sel = [f"{x},{y}" for y in range(screen.lines) for x in range(screen.columns)
           if screen.buffer[y][x].fg == SEL_FG]
    frame = [ln for ln in text.splitlines() if "fps · frames" in ln]
    return text + "\n-- selected-colour cells: %d --\n-- %s --" % (len(sel), frame[0].strip() if frame else "")

if __name__ == "__main__":
    bin_path = sys.argv[1]
    which = sys.argv[2] if len(sys.argv) > 2 else "all"
    scripts = {
        "basic": [("after 2s", None, 2.0), ("emoji (e)", b"e", 0.6), ("anim off (a)", b"a", 1.2), ("quit prompt", b"\x03", 0.4)],
        "stress": [("stress (s)", b"s", 0.8), ("pgdn", b"\x1b[6~", 0.4), ("end (G)", b"G", 0.4)],
        "select": [("down", b"j", 0.4), ("enter", b"\r", 0.6), ("esc", b"\x1b", 0.4)],
        # SGR mouse: press left button at the given 1-based column,row.
        "mouse": [(f"click {c},{r}", ("\x1b[<0;%d;%dM" % (c, r)).encode(), 0.6)
                  for (c, r) in [(40, 4), (5, 14), (0, 0)]],
    }
    if which == "mouse":
        # only the clicks that land on real bricks
        items = [(n, p, w) for (n, p, w) in scripts["mouse"] if p is not None and not n.endswith("0,0")]
        scripts = {"mouse": items + [("click empty", b"\x1b[<0;100;30M", 0.6)]}
    if which == "mouse":
        os.environ["SESSION_WALL_DEBUG_MOUSE"] = "1"
        scripts = {"mouse": [("wait", None, 3.0), ("click top-left brick", b"\x1b[<0;5;3M", 0.8)]}
    for name, scr in run(bin_path, scripts[which]):
        print(f"===== {name} =====")
        print(scr)
