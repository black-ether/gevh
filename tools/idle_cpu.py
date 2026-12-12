#!/usr/bin/env python3
"""Measure the demo's CPU use in a pty: animation on vs animation off.

Reads /proc/<pid>/stat for the child so the number is the program's own CPU, not the harness's.
"""
import os, pty, select, sys, time, fcntl, termios, struct, signal

BIN = sys.argv[1] if len(sys.argv) > 1 else "target/release/gevh"

def cpu_ticks(pid):
    with open(f"/proc/{pid}/stat") as f:
        data = f.read()
    rest = data.rsplit(")", 1)[1].split()
    return int(rest[11]) + int(rest[12])  # utime + stime

def measure(pid, fd, seconds, label):
    t0 = cpu_ticks(pid); w0 = time.time()
    end = w0 + seconds
    while time.time() < end:
        r, _, _ = select.select([fd], [], [], 0.05)
        if fd in r:
            try: os.read(fd, 65536)
            except OSError: break
    used = (cpu_ticks(pid) - t0) / os.sysconf("SC_CLK_TCK")
    wall = time.time() - w0
    print(f"{label:<28} {used:6.3f}s CPU over {wall:5.1f}s wall  => {100*used/wall:5.2f}% of one core")

def main():
    pid, fd = pty.fork()
    if pid == 0:
        os.environ["TERM"] = "xterm-256color"
        os.execv(BIN, [BIN])
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 130, 0, 0))
    time.sleep(2.0)
    def drain(d):
        end = time.time() + d
        while time.time() < end:
            r, _, _ = select.select([fd], [], [], 0.05)
            if fd in r:
                try: os.read(fd, 65536)
                except OSError: return

    measure(pid, fd, 10, "anim on (live arrivals)")
    os.write(fd, b"a"); drain(0.4)
    measure(pid, fd, 10, "anim OFF, Session still live")
    # stress mode: no animation at all, 5000 bricks
    os.write(fd, b"s"); drain(0.6)
    measure(pid, fd, 10, "stress mode (idle)")
    os.write(fd, b"\x1b[6~"); drain(0.05); os.write(fd, b"\x1b[6~"); drain(0.05)
    os.write(fd, b"G")
    measure(pid, fd, 10, "stress mode, paging (G)")
    os.write(fd, b"\x03y")
    try: os.kill(pid, signal.SIGKILL)
    except ProcessLookupError: pass
    os.waitpid(pid, 0)

main()
