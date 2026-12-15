#!/usr/bin/env python3
"""Boot test of BeeCodersOs for the Raspberry Pi: starts the kernel in QEMU's
Raspberry Pi 3B, types commands on the serial console, checks the answers and
the picture on the (emulated) HDMI screen.

    boot_pi.py KERNEL8_IMG [CARD_IMG] [-v]

With CARD_IMG it also checks that the card image holds exactly this kernel.
QEMU does not run the Pi's own firmware (bootcode.bin, start.elf): that part
of the start-up can only be tried on a real board.

Needs qemu-system-aarch64 (path in $QEMU_PI, else from PATH).
"""

import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
PROMPT = b"bee:pi$ "
TIMEOUT = 20


class Machine:
    def __init__(self, kernel: Path, verbose: bool):
        self.verbose = verbose
        self.dir = tempfile.mkdtemp(prefix="beepi-")
        self.qmp_path = os.path.join(self.dir, "qmp")
        qemu = os.environ.get("QEMU_PI") or shutil.which("qemu-system-aarch64")
        if not qemu or not Path(qemu).exists():
            sys.exit("boot_pi: qemu-system-aarch64 not found (see pi/README.md)")
        self.proc = subprocess.Popen(
            [qemu, "-M", "raspi3b", "-kernel", str(kernel), "-display", "none", "-monitor", "none",
             "-serial", "stdio", "-no-reboot", "-qmp", f"unix:{self.qmp_path},server=on,wait=off"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0)
        os.set_blocking(self.proc.stdout.fileno(), False)
        self.seen = b""

    def read_until(self, marker: bytes) -> str:
        """Everything printed up to and including `marker`."""
        end = time.time() + TIMEOUT
        while marker not in self.seen:
            if time.time() > end:
                raise AssertionError(f"timeout waiting for {marker!r}; got:\n{self.seen.decode(errors='replace')}")
            chunk = self.proc.stdout.read()
            if chunk:
                self.seen += chunk
                if self.verbose:
                    sys.stdout.write(chunk.decode(errors="replace"))
                    sys.stdout.flush()
            elif self.proc.poll() is not None:
                raise AssertionError(f"QEMU ended; got:\n{self.seen.decode(errors='replace')}")
            else:
                time.sleep(0.02)
        at = self.seen.index(marker) + len(marker)
        out, self.seen = self.seen[:at], self.seen[at:]
        return out.decode(errors="replace").replace("\r", "")

    def command(self, text: str) -> str:
        """Type a command; its output, without the echo and the next prompt."""
        self.proc.stdin.write(text.encode() + b"\r")
        out = self.read_until(PROMPT)
        return out[len(text):].removesuffix(PROMPT.decode()).strip("\n")

    def screenshot(self, path: Path):
        s = socket.socket(socket.AF_UNIX)
        s.settimeout(TIMEOUT)
        s.connect(self.qmp_path)
        f = s.makefile("rw")
        f.readline()  # greeting
        for cmd in ({"execute": "qmp_capabilities"},
                    {"execute": "screendump", "arguments": {"filename": str(path), "format": "ppm"}}):
            f.write(json.dumps(cmd) + "\n")
            f.flush()
            while True:
                answer = json.loads(f.readline())
                if "error" in answer:
                    raise AssertionError(f"QMP: {answer}")
                if "return" in answer:
                    break
        s.close()

    def close(self):
        if self.proc.poll() is None:
            self.proc.kill()
        self.proc.wait()
        shutil.rmtree(self.dir, ignore_errors=True)


def read_ppm(path: Path):
    data = path.read_bytes()
    fields, pos = [], 0
    while len(fields) < 4:
        end = pos
        while not data[end:end + 1].isspace():
            end += 1
        fields.append(data[pos:end])
        pos = end + 1
    assert fields[0] == b"P6", fields
    return int(fields[1]), int(fields[2]), data[pos:]


def check(name: str, ok: bool, detail: str = ""):
    print(f"  {'ok  ' if ok else 'FAIL'} {name}" + (f": {detail}" if detail and not ok else ""))
    if not ok:
        check.failed += 1


check.failed = 0


def main():
    args = [a for a in sys.argv[1:] if a != "-v"]
    verbose = "-v" in sys.argv
    if not args:
        sys.exit(__doc__)
    kernel = Path(args[0])
    m = Machine(kernel, verbose)
    try:
        banner = m.read_until(PROMPT)
        check("banner names the OS", "BeeCodersOs" in banner and "for Raspberry Pi" in banner, banner)
        check("board recognised", "board:  Raspberry Pi 3 Model B (revision a02082)" in banner, banner)
        check("memory reported", "memory: 9" in banner and "MiB for the OS" in banner, banner)
        check("dropped from EL2 to EL1", "Cortex-A53, started at EL2, running at EL1" in banner, banner)
        check("screen found", "screen: 1280x720, 80 columns x 22 rows" in banner, banner)

        # The HDMI picture, before more lines scroll the banner away: the size
        # we asked for, the background colour, and text in the banner's two colours.
        shot = ROOT / "build" / "pi" / "screen.ppm"
        m.screenshot(shot)
        w, h, pixels = read_ppm(shot)
        check("screen is 1280x720", (w, h) == (1280, 720), f"{w}x{h}")
        colours = {}
        for i in range(0, len(pixels), 3):
            c = pixels[i:i + 3]
            colours[c] = colours.get(c, 0) + 1
        background, text, honey = bytes((0x15, 0x14, 0x0F)), bytes((0xEC, 0xE8, 0xDE)), bytes((0xE9, 0xB0, 0x4F))
        check("background fills most of the screen", colours.get(background, 0) > w * h * 0.8, str(len(colours)))
        check("text is drawn", colours.get(text, 0) > 5000, str(colours.get(text, 0)))
        check("the banner line is honey coloured", colours.get(honey, 0) > 1000, str(colours.get(honey, 0)))
        check("no other colours", set(colours) <= {background, text, honey}, str(len(colours)))

        out = m.command("help")
        check("help lists the commands", all(c in out for c in ("help", "info", "uptime", "reboot")), out)
        out = m.command("info")
        check("info repeats the board", "Raspberry Pi 3 Model B" in out and "screen:" in out, out)
        out = m.command("uptime")
        check("uptime answers", out.startswith("up 0 min "), out)
        out = m.command("nonsense arg")
        check("unknown command is reported", out == "nonsense: no such command (try help)", out)
        out = m.command("")
        check("empty line gives a new prompt", out == "", out)
        # Backspace: "infx", erase the x, add "o".
        m.proc.stdin.write(b"infx\x7fo\r")
        out = m.read_until(PROMPT)
        check("backspace edits the line", "board:" in out, out)

        # By now the 22 rows are full and the screen has scrolled.
        for _ in range(12):
            m.command("uptime")
        scrolled = ROOT / "build" / "pi" / "screen-scrolled.ppm"
        m.screenshot(scrolled)
        _w, _h, pixels = read_ppm(scrolled)
        after = {pixels[i:i + 3] for i in range(0, len(pixels), 3)}
        check("scrolling moved the banner off the screen", after == {background, text}, str(len(after)))
        last_row = pixels[(8 + 21 * 32) * w * 3:(8 + 22 * 32) * w * 3]
        check("the prompt is on the last row", text in {last_row[i:i + 3] for i in range(0, len(last_row), 3)})

        # `reboot` resets the board; QEMU runs with -no-reboot, so it ends.
        m.proc.stdin.write(b"reboot\r")
        m.read_until(b"restarting")
        try:
            m.proc.wait(timeout=TIMEOUT)
            check("reboot resets the board", True)
        except subprocess.TimeoutExpired:
            check("reboot resets the board", False, "QEMU still runs")
    except AssertionError as e:
        check("boot", False, str(e))
    finally:
        m.close()

    if len(args) > 1:
        sys.path.insert(0, str(ROOT / "tools"))
        import piimage
        tree = piimage.read_tree(Path(args[1]))
        check("card image holds this kernel", tree.get("kernel8.img") == kernel.read_bytes())
        check("card image holds the firmware and config.txt",
              all(tree.get(n) for n in ("bootcode.bin", "start.elf", "fixup.dat", "config.txt")), str(list(tree)))

    print("pi boot test:", "FAILED" if check.failed else "passed")
    sys.exit(1 if check.failed else 0)


if __name__ == "__main__":
    main()
